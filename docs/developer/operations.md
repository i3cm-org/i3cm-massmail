# Operations, hooks, filters and errors

The operations run in the caller's identity (`POST /v1/modules/massmail/ops/<op>` with a JSON
body and a bearer token). Steps marked *(system)* write as the module's carrier `system` after the
operation checked the caller. The declaration is [`i3cm/module.ts`](../../i3cm/module.ts), the code
[`ops/logic/src`](../../ops/logic/src). Files travel only through upload ids of the kernel: upload
first (`POST /v1/uploads`), then pass the handle. [walkthrough.md](walkthrough.md) shows every
call with `curl`.

The first part of this page is what is built. The module is in the middle of a change: it no
longer builds or sends messages itself, and the hand-over of the approved mails to the `mail`
module (`sendBatch`) is not built yet. **Built mailings are therefore not sent at all for now.**
What is still to come is in [Planned interface](#planned-interface-next-milestone) at the end.

## Operations

| Operation | Parameters | Result |
|---|---|---|
| `createMailing` | `name`, `mailbox` (id of a `mail:Mailbox`), `subject`, `body`, and `toColumns` or `to` (at least one of the two must name a To address); optional `letterhead`, `room`, and every other template and recipient attribute of [`massmail:Mailing`](types.md#massmailmailing) | `{mailing, fields}`: the new mailing (`draft`) and the columns the template uses |
| `loadRecipients` | first call: `id`, `upload`; optional `filename` (default `recipients.csv`), `mediaType`, `format` (`csv`, `xlsx`, `ods`, `json`; else from name and type), `delimiter`, `sheet`. Following calls: `id` only | `{mailing, rows, loaded, left, skipped, columns, fields}`; creates at most 40 rows per call *(system)*, call until `left` is 0 |
| `preview` | `id`; optional `line` (of the list) or `row` (an object of column → value). With neither, the first row of the loaded list | `{subject, html, text, images, to, cc, bcc, attachments, size, warnings}`; nothing is stored |
| `renderBatch` | `id`; optional `limit` (default and at most 25) | `{mailing, rendered, failed, left}`; call until `left` is 0 *(system)*. After a change: `{mailing, restarted: true, reset, left}` |
| `progress` | `id` | `{mailing, status, rows, loaded, checked, deliveries}`: rows loaded, rows checked (`checkedSeq`), and the number of rows per status (`pending`, `rendered`, `renderFailed`, `failed`) |
| `approve` | `id`, `count` (the number of checked mails the caller looked at) | `{mailing, approved}`: creates the approval in the caller's identity and sets the mailing to `approved` *(system)*; queues nothing |
| `cancel` | `id` | `{mailing, status: "cancelled"}`; writes only the status of the mailing *(system)* |

Notes:

- **`createMailing`** refuses a mailing without `toColumns` and without `to`
  (`massmail.bad_params`, `param: "toColumns"`). `body` must be a string; `maxMailSizeKb` is 1 to
  2048 (default 2048), because `mail` takes at most 2 MiB per mail. `onBehalfOf` is refused
  (`massmail.bad_params`): `mail` writes the `Sender` header itself. The mailbox must give a
  sender address: the first of `sendFrom`, `smtpAccount` and `account` that is set, and it must be
  an address (`massmail.no_sender`).
- **`loadRecipients`** works only on a `draft`. The first call (with `upload`) reads and checks
  the whole list, stores it as the content of the mailing, keeps the reading options and the
  column settings `toColumns`, `ccColumns`, `bccColumns`, `skipColumn` and `attachmentColumn` in
  `listOptions`, and creates the first 40 rows. Every following call (without `upload`) reads the
  stored list with these options, checks it against `listSha256` (`massmail.changed` if the content
  of the mailing was replaced) and creates the next 40 rows; at 2000 rows that is 50 calls. A call
  after the last one writes nothing and answers `left: 0`. `upload` at a mailing that has a list
  is `massmail.already_loaded`: a second list needs a new mailing. While the list is being loaded
  (`0 < loaded < rows`) the columns kept in `listOptions` cannot change (`massmail.loading`), and
  `renderBatch` refuses with `massmail.loading`.
- **Order of the rows.** Rows are numbered `seq` from 1 without gaps: rows that name no file in
  `attachmentColumn` first, then by the normalized name of the file (`./a.pdf` and `a.pdf` are the
  same), within that by line. Rows naming the same file follow each other, so they can share a
  package at the hand-over. Rows are checked and will be handed over in this order, not in the
  order of the list.
- **Values and addresses.** A list with any unusable line is refused as a whole and the error
  names the lines (`massmail.bad_rows`, the first 20). Values are trimmed; line breaks inside a
  cell are kept (`\r\n` and `\r` become `\n`), tabs become spaces, other control characters are
  removed. An address cell is made one line, then split at `,` and `;`; each part is bare or
  `Name <address>`, of which only the address is kept. An address is what `mail` takes: exactly
  one `@` with something on both sides, printable ASCII only, none of `<>,;:"()[]\`. The caller
  needs write on the mailing.
- **`preview`** takes `row` when both `row` and `line` are given. It does not need the sender
  address of the mailbox. A `line` that is not in the list,
  or no parameter before a list is loaded, is `massmail.no_line`. `size` is counted as `mail`
  counts it: the base64 length (4·⌈n/3⌉ bytes) of HTML, text, images and attachments. `images`
  lists `cid`, `filename`, `mediaType` and `bytes` of each inline image; `attachments` the file
  names as the recipient sees them: the file name of the content, or `attachment-<n>` (its
  place among the attachments of the mail) when the content has none, as `mail` names it.
- **`renderBatch`** checks each pending row as one entry for `mail`: it builds the parts, checks
  them against the rules of `mail` (addresses, at most 100 recipients, a subject, no control
  characters in a header, no SVG image, at most 100 images and 50 attachments, the size) and
  stores the subject, the size (`bytes`), the per-row file (`file`) and a hash of the parts
  (`partsHash`) at the row; it stores **no message**. A row that fails becomes `renderFailed`
  with the reason in `renderError`. The mailing keeps the pointer `checkedSeq`: every row up to
  it is checked, every row after it is `pending`. A call reads only the next rows after it, at
  most `limit`, checks them in `seq` order and moves the pointer behind them; it stops early after
  about two seconds, but always checks at least one row. `left` is the number of rows after the
  pointer. Each file of the mailing is read and hashed at most once per call. `limit` above 25 is
  `massmail.bad_params`. A row missing from the expected range is `massmail.changed`. With
  `sesConfigurationSet` the id of the mailing and of the row must be fit for an SES tag (ASCII
  letters, digits, `_` and `-`, fewer than 256 characters), else the row fails.
- **A change** of anything the mails are built from (template, letterhead, assets, list, the
  sender address of the mailbox) makes the next `renderBatch` a reset: it only sets up to 50
  checked or failed rows back to `pending`, from the pointer down, and answers `{restarted: true,
  reset, left}` with `left` the rows still to check; the calls after it check again. A loop until
  `left` is 0 covers both.
- **`approve`** is accepted only from an account of a person (`base:PersonAccount`) who may
  create a `massmail:Approval`, and only on a `draft` whose rows are all checked, none failed,
  with an unchanged fingerprint and a matching `count`. With `fourEyes` the author is refused. It
  is called once; a second call is `massmail.not_approvable`.
- **`cancel`** stops a mailing in any state; the rows keep their state.
- **`progress`** reads only the rows that failed: the counts of `pending` and `rendered` come from
  `loaded` and `checkedSeq`.

## Hooks

| Type | On | Operation |
|---|---|---|
| `massmail:Mailing` | create, update; link and unlink of `mailbox` and `letterhead` | `checkMailing` (before) |
| `massmail:Delivery` | create, update, delete (also attach and detach of the type) | `checkRow` (before) |

`checkMailing` lets the carrier `system` through. For everyone else: a new mailing is a `draft`
created by the caller; the state attributes (`status`, `createdBy`, `renderedHash`, `checkedSeq`,
`approvedBy`, `approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`,
`loaded`, `listOptions`, `handedSeq`, `handedAt`, `generator`) cannot be written; `fourEyes`
cannot be switched off; an approved or cancelled mailing, its mailbox and its letterhead cannot
change (`massmail.mailing_fixed`); `maxMailSizeKb` stays within 1 to 2048 on every write
(`massmail.bad_params`); while the list is being loaded, `toColumns`, `ccColumns`, `bccColumns`,
`skipColumn` and `attachmentColumn` cannot change (`massmail.loading`).

`checkRow` lets the carrier `system` through and refuses everyone else, in every state of the
mailing (`massmail.module_only`). A row is a part of its mailing, and on kernel 0.12 the rights on
the mailing reach its rows; without the hook an author could change, delete or add rows. Rows are
created by `loadRecipients` and written by `renderBatch` (and, once built, `sendBatch`); none is
deleted on its own. Rows deleted together with their mailing run no hooks, so deleting a mailing
deletes its rows. See [who writes what](../architecture.md#who-writes-what).

Neither hook can be called as an operation (`hookOnly`).

## Filters

| Filter | Type | Selects |
|---|---|---|
| `renderFailed` | `massmail:Delivery` | Rows whose mail could not be checked |
| `handFailed` | `massmail:Delivery` | Rows `mail` refused at the hand-over (none until `sendBatch` is built) |

## Errors

Every error is JSON with `error_id`, `description`, `params` and a `hint` that names the next step.

| HTTP | Codes |
|---|---|
| 400 | `massmail.bad_params` (a parameter is missing or wrong; `params.param` names it), `massmail.too_many_parts` (more than 500 assets), `massmail.unknown_operation` (no operation of that name; the hint lists them) |
| 403 | `massmail.human_required` (only a person approves) |
| 404 | `massmail.not_a_mailing`, `massmail.not_readable`, `massmail.no_line` |
| 409 | `massmail.not_draft`, `massmail.already_loaded`, `massmail.changed`, `massmail.count_mismatch`, `massmail.not_approvable`, `massmail.four_eyes`, `massmail.no_rows`, `massmail.render_failed_rows`, `massmail.mailing_fixed`, `massmail.loading` (the list is not loaded completely, or a column it depends on is changed while loading), `massmail.module_only` (someone but the module creates, changes or deletes a row) |
| 422 | `massmail.bad_list`, `massmail.bad_rows`, `massmail.missing_columns`, `massmail.bad_template`, `massmail.render_failed`, `massmail.too_large`, `massmail.too_many_rows`, `massmail.no_sender`, `massmail.bad_address`, `massmail.no_recipient` |

`massmail.not_rendered`, `massmail.not_approved` and `massmail.not_dispatcher` are declared with
their status for the hand-over and not raised yet. A refused right is the kernel's
`rights.denied`. Errors of the kernel are passed on unchanged, among them `module.timeout` (the
call ran longer than 10 seconds and wrote nothing) and `module.content_too_large` (a list or asset
above 16 MiB).

## Planned interface (next milestone)

**Planned (next milestone):** everything in this section is specified and not built. Names and
numbers can still change until it is. The reasons are in
[architecture](../architecture.md#next-milestone) and in the
[decisions](../decisions/README.md).

### Operations

| Operation | Parameters | Result | Against what is built |
|---|---|---|---|
| `approve` | `id`, `count`; optional `autoSend` (default true) | `{mailing, approved, dispatcher, generator?}`. Also sets `dispatcher` to the approver's account and creates the generator | changed |
| `sendBatch` | `id`; optional `limit` (default and at most 20), `giveUp`, `resume` | `{mailing, status, handed, existing, failed, handedSeq, rows, more, results}`; hands the next rows to `mail:sendRendered` | **new** |
| `cancel` | `id` | first call as built; every further call cancels up to 50 mails at `mail` (`mail:cancelCampaign`): `{mailing, status, cancelled, more}` | changed |
| `progress` | `id`; optional `mails` | as built, plus `handedSeq`, `dispatcher`, `generator?`, `handed`; with `mails: true` also the mails at `mail` by sending state | changed |

### Handing over: `sendBatch`

1. **Who.** Only the account in `Mailing.dispatcher` may call it, and that is always the person
   who approved; anyone else gets `massmail.not_dispatcher`. `mail` checks the same again at
   `sendRendered`, together with the mailing's status. The call runs in that person's identity,
   also when the generator makes it: with the rights the person has at the time of each run.
2. **The generator.** `approve` creates a generator of the kernel in the approver's identity that
   calls `sendBatch {id}` once a minute and removes itself when every row is handed over or the
   mailing is cancelled. With `autoSend: false` there is none and the approver calls `sendBatch`
   in a loop; both may run side by side. After three failed runs in a row the kernel lets a
   generator rest: the approver then calls `sendBatch` by hand and wakes it with `resume: true`.
3. **A package.** The next rows in hand-over order, as long as they share the same per-row
   attachment, fit into 2 MiB together and are at most `limit`. Each mail is built again and
   compared with the hash kept at the row; a difference stops the call with `massmail.changed`
   and hands nothing over.
4. **All or nothing.** The call to `mail:sendRendered` and the module's own bookkeeping are one
   order of the kernel: either the mails are queued at `mail` and the mailing's pointer
   (`handedSeq`) stands behind them, or nothing happened. Repeating a failed call hands over the
   same rows under the same keys; a row goes out at most once.
5. **Entries `mail` refuses** (too large, bad address) make their row `failed` with the reason in
   `error`; the other rows of the package are handed over. A failed row is not tried again; it is
   found with the filter `handFailed`.
6. **When a call fails as a whole** (time, a kernel error): repeat it; after two failures halve
   `limit`; when `limit: 1` fails twice, `giveUp: true` marks that one row as `failed` and moves
   on. `massmail.changed` and `massmail.render_failed` are not repeated: something changed after
   the approval and has to be put back, or the mailing cancelled.

### Rights the approver needs

| Where | Profile | Why |
|---|---|---|
| `massmail` | `massmail:approver` | to approve; the hand-over reads the mailing and its attachments as `reader`, which `approver` includes |
| `mail` | read on the mailbox (`mail:mailboxUser`) | the sender address |
| `mail` | `mail:importer` or `mail:clerk` | to create mails in the room of the mailbox; `approve` checks it first (`massmail.not_sender`), so that no mailing is approved that nobody can hand over |

### Profiles, hooks and filters

- **Hooks:** new `checkApproval` on `massmail:Approval`: only the approval `approve` creates
  stands, and nobody but the module changes or deletes it (`massmail.module_only`). The approval
  records hashes over its rows in blocks of 20 (`rowHashes`).

### Errors

| Code | HTTP | When |
|---|---|---|
| `massmail.not_sender` | 409 | `approve` by a person who may not create mails in the room of the mailbox |
| `massmail.not_dispatcher` | 404 | `sendBatch` by an account that is not the mailing's `dispatcher` |
| `massmail.not_approved` | 409 | `sendBatch` on a mailing that is not approved or has no approval of its fingerprint |
| `massmail.changed` | 409 | also: the sender, a row or the parts of a row differ from what was approved |
| `massmail.render_failed` | 422 | a row can no longer be built at hand-over |
| `massmail.loading` | 409 | also `approve` before the list is loaded completely |
| `massmail.module_only` | 409 | also: someone but the module changes or deletes an approval, or creates one that does not fit its mailing |
| `massmail.bad_answer` | 502 | the answer of `mail` does not fit the request |

Errors of `mail` come through unchanged, among them `mail.not_sender` (the caller lost the right
to create mails at the mailbox) and `mail.campaign_not_released` (the mailing is not approved, or
the caller is not its dispatcher).

### Breaking changes against 0.1.0

This state of the module is `0.2.0`; `0.1.0` was the version with its own sending queue. A client
or drone written against `0.1.0` breaks at these points. All are built already except the second
half of 7.

1. `sendJob` and `sent` are gone, with the filters `needsSend` and `readyToSend` and the profile
   `massmail:dispatcher`. A sending drone needs only the access the `mail` module gives it.
2. `recordEvent`, `massmail:Event`, the profile `massmail:eventSink`, the filters `bounced` and
   `complained` and the attributes `outcome` and `outcomeAt` are gone; events are the business of
   the module `mail-ses`.
3. `approve` no longer queues and no longer returns `queued` and `left`; it is called once.
4. `loadRecipients` must be called until `left` is 0; one call loads at most 40 rows. The rows are
   numbered in the order of the file they name, not of the list.
5. `renderBatch`: a smaller limit (at most 25), no stored message, the restart is a call of its
   own, and `left` counts the rows after the pointer `checkedSeq`.
6. `preview` returns no `eml` and no `rcpt`; recipients come as `to`, `cc`, `bcc`; an image
   reports `bytes` (its length), the mail its `size`.
7. `cancel` answers `{mailing, status}` instead of `{mailing, cancelled, left}` and writes no
   rows; once `sendBatch` is built it must be repeated while `more` is true to cancel the mails
   already handed over.
8. `massmail:Delivery` has no content, no `rcpt` and no sending state: the statuses `queued`,
   `sent` and `cancelled` and the attributes `messageId`, `queuedAt`, `retryAfter`,
   `sendAttempts`, `sendError`, `smtpResponse` and `sentAt` are gone. The mail and its state will
   be at the `mail:Mail` with `campaign` (the mailing) and `campaignKey` (the row). Rows can be
   written by the module only (`checkRow`).
9. `massmail:Approval` refers to its mailing with a plain reference, no longer as a part: its
   rights come from its room only, and it stays when the mailing is deleted (`mailingId`).
10. `onBehalfOf` is refused: `mail` writes the `Sender` header itself.
11. The sender address is the first of `sendFrom`, `smtpAccount` and `account` of the mailbox
    that is set, and it must be an address.
12. Address cells are split at `,` as well as `;`; `"Meier, Hans" <h@example.org>` is now two
    parts and makes the list fail. Display names are dropped; only printable ASCII addresses are
    taken (no umlauts).
13. Attachments are called by the file name of their content, not by the asset's `name`; a
    per-row file without a file name at its content makes its row fail.
14. `maxMailSizeKb` is at most 2048, and the size counted is that of the encoded parts handed to
    `mail`, not of a finished message.
15. SVG images are refused at their row instead of being converted to PNG.
16. Kernel 0.12 is required.
17. The error codes `massmail.not_a_delivery`, `massmail.not_queued`, `massmail.cancelled` and
    `massmail.not_event_sink` are gone; `massmail.loading` and `massmail.module_only` are new.
18. There is no migration of data: mailings of version 0.1.0 are cancelled or deleted before the
    update.
