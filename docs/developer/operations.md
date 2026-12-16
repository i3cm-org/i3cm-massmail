# Operations, hooks, filters and errors

The operations run in the caller's identity (`POST /v1/modules/massmail/ops/<op>` with a JSON
body and a bearer token). Steps marked *(system)* write as the module's carrier `system` after the
operation checked the caller. The declaration is [`i3cm/module.ts`](../../i3cm/module.ts), the code
[`ops/logic/src`](../../ops/logic/src). Files travel only through pickup tickets of the kernel: send
the file with an upload token (`POST /v1/upload-tokens`), then pass the ticket (`tk_…`), as
`upload` to `loadRecipients` and as `ticket` to the kernel's `content` operation. [walkthrough.md](walkthrough.md) shows every
call with `curl`.

The first part of this page is what is built. The module builds and sends no message itself: the
person who approved a mailing hands its mails over to the `mail` module with `sendBatch`, and
`mail` queues, sends and keeps them. For now `sendBatch` is called by hand; the generator that
calls it once a minute, cancelling the mails already queued at `mail`, and counting them in
`progress` are still to come, in [Planned interface](#planned-interface-next-milestone) at the
end.

## Operations

| Operation | Parameters | Result |
|---|---|---|
| `createMailing` | `name`, `mailbox` (id of a `mail:Mailbox`), `subject`, `body`, and `toColumns` or `to` (at least one of the two must name a To address); optional `letterhead`, `room`, and every other template and recipient attribute of [`massmail:Mailing`](types.md#massmailmailing) | `{mailing, fields}`: the new mailing (`draft`) and the columns the template uses |
| `loadRecipients` | first call: `id`, `upload`; optional `filename` (default `recipients.csv`), `mediaType`, `format` (`csv`, `xlsx`, `ods`, `json`; else from name and type), `delimiter`, `sheet`. Following calls: `id` only | `{mailing, rows, loaded, left, skipped, columns, fields}`; creates at most 40 rows per call *(system)*, call until `left` is 0 |
| `preview` | `id`; optional `line` (of the list) or `row` (an object of column → value). With neither, the first row of the loaded list | `{subject, html, text, images, to, cc, bcc, attachments, size, warnings}`; nothing is stored |
| `renderBatch` | `id`; optional `limit` (default and at most 25) | `{mailing, rendered, failed, left}`; call until `left` is 0 *(system)*. After a change: `{mailing, restarted: true, reset, left}` |
| `progress` | `id` | `{mailing, status, rows, loaded, checked, handedSeq, handed, dispatcher, deliveries}`: rows loaded, rows checked (`checkedSeq`), the hand-over pointer, the rows handed over (`handedSeq` less the rows `mail` refused), the dispatcher, and the number of rows per status (`pending`, `rendered`, `renderFailed`, `failed`) |
| `approve` | `id`, `count` (the number of checked mails the caller looked at); optional `autoSend`, only `false` | `{mailing, approved, dispatcher}`: creates the approval in the caller's identity and sets the mailing to `approved` with the caller as `dispatcher` *(system)*; queues nothing |
| `sendBatch` | `id`; optional `limit` (default and at most 20); `giveUp` and `resume` only `false` | `{mailing, status, handed, existing, failed, handedSeq, rows, more, results}`: hands the next rows to `mail:sendRendered` in one package (caller), then moves `handedSeq` behind them *(system)*; call until `more` is false |
| `cancel` | `id` | `{mailing, status: "cancelled", handedSeq, more}`; writes only the status of the mailing *(system)*; `more` is true when rows were handed over already, whose mails stay queued at `mail` (see the note) |

Notes:

- **`createMailing`** refuses a mailing without `toColumns` and without `to`
  (`massmail.bad_params`, `param: "toColumns"`). `body` must be a string; `maxMailSizeKb` is 1 to
  2048 (default 2048), because `mail` takes at most 2 MiB per mail. `onBehalfOf` is refused
  (`massmail.bad_params`): `mail` writes the `Sender` header itself. The mailbox must give a
  sender address: the first of `sendFrom`, `smtpAccount` and `account` that is set, and it must be
  an address (`massmail.no_sender`). `fromName` and `replyTo` go with every package to `mail`, so
  they are checked as `mail` takes them (`massmail.bad_params` with `param`): `replyTo` holds plain
  addresses only (the rule below, no `Name <address>`, no spaces), `fromName` is one line without
  control characters and at most 2000 characters. The hook `checkMailing` applies the same rule to
  every later write, and `renderBatch` and `approve` refuse a mailing that breaks it.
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
  `massmail.bad_params`. A row missing from the expected range is `massmail.changed`. The ids of
  the mailing and of the row become `campaign` and `key` at `mail` and the values of the SES tags:
  they must be ASCII letters, digits, `_` and `-`, fewer than 256 characters (never `|`), else the
  row fails. The ids the kernel gives are UUIDs and always fit.
- **Assets.** Every call that builds or checks mails (`preview`, `renderBatch`, `approve`, `sendBatch`) reads
  and hashes all assets of role `asset` and `attachment` of the mailing and its letterhead. They
  may hold at most 8 MiB together (`massmail.too_many_parts`, checked by the size the kernel gives
  before anything is read), so that the work of a call before its first mail stays bounded. A
  per-row file (role `file`) is read only for the rows that name it, and not at all when it is
  larger than a mail can be (the row fails with `massmail.too_large`).
- **A change** of anything the mails are built from (template, letterhead, assets, list, the
  sender address of the mailbox, `fromName`, `replyTo`) makes the next `renderBatch` a reset: it only sets up to 50
  checked or failed rows back to `pending`, from the pointer down, and answers `{restarted: true,
  reset, left}` with `left` the rows still to check; the calls after it check again. A loop until
  `left` is 0 covers both.
- **`approve`** is accepted only from an account of a person (`base:PersonAccount`) who may
  create a `massmail:Approval`, and only on a `draft` whose list is loaded completely
  (`massmail.loading`) and whose rows are exactly the ones loaded, numbered 1 to `rows` with each
  number once (`massmail.changed`), all checked, none failed, with an unchanged fingerprint and a
  matching `count`. The mailbox must have a sender address (`massmail.no_sender`), and the caller
  must be allowed to create mails in the room of the mailbox at `mail` (`massmail.not_sender`),
  so that no mailing is approved that nobody can hand over. `fromName` and `replyTo` must be
  values `mail` takes (`massmail.bad_params`). With `fourEyes` the author is refused: the account
  in `createdBy` and the account the kernel records as the creator of the mailing; a mailing
  without `createdBy` is not approved at all with `fourEyes` (`massmail.four_eyes`). An account the
  carrier cannot read as a `base:PersonAccount` is no person (`massmail.human_required`). It is
  called once; a second call is `massmail.not_approvable`. In one order it creates
  the approval in the caller's identity, with the fingerprints of the rows in blocks of 20
  (`rowHashes`, see [types](types.md#massmailapproval)), and sets the mailing to `approved` with
  `approvedBy` and `dispatcher` the caller, `sender` the mailbox's sender address and
  `handedSeq` 0. It is the one operation that reads every row of a mailing. It does not create a
  generator yet: `autoSend: true` is refused (`massmail.bad_params`), `false` or none is taken,
  and the approver calls `sendBatch` directly.
- **`sendBatch`** is described in [Handing over](#handing-over-sendbatch) below.
- **`cancel`** stops a mailing in any state; the rows keep their state, and `mail` is not called,
  so the stop always succeeds. From then on `sendBatch` hands nothing over
  (`massmail.not_approved`), `mail` takes no further mail of the mailing, and mails of the mailing
  already queued at `mail` no longer move into its send window; mails `mail` has taken for
  sending already can still go out. A `cancel` that meets a `sendBatch` writing the mailing at the
  same time fails with `version.changed`: repeat it. `more` does not ask for another call of
  `cancel`: it says that rows were handed over already. Their mails **stay `queued` at `mail`**;
  this module does not cancel them yet. Once the mailing is cancelled, anyone who may create mails
  in the room of the mailbox (`mail:importer` or `mail:clerk`), the dispatcher included, can
  cancel them at `mail` with `mail:cancelCampaign {mailbox, campaign}` (`campaign` is the id of
  the mailing), repeated while its `more` is true.
- **`progress`** reads only the rows that failed: the counts of `pending` and `rendered` come from
  `loaded` and `checkedSeq`.

## Handing over: `sendBatch`

1. **Who.** Only the account in `Mailing.dispatcher` may call it, and that is always the person
   who approved (`massmail.not_dispatcher`, 404, for anyone else). The call runs in that
   person's identity, with the rights the person has at the time. `mail` checks again at every
   package that the mailing is approved and that the caller is its dispatcher.
2. **What is checked first.** The mailing must be `approved`, with exactly one approval whose
   fingerprint is the mailing's and which holds the fingerprints of the rows
   (`massmail.not_approved`). The caller must be able to read the mailbox
   (`massmail.not_readable`), and its sender address must still be the one at the approval
   (`massmail.changed`). `giveUp` and `resume` are refused unless `false`.
3. **The rows.** The next rows are those after the pointer `handedSeq`, at most `limit`. The call
   reads, as the carrier, the blocks of 20 rows they lie in (at most two blocks, 40 rows): these
   must be exactly the rows numbered there, each once, and their fingerprints must equal the
   approval's (`rowHashes`); the next rows must be `rendered`. Otherwise nothing is handed over
   and the call fails with `massmail.changed`, naming `seq` or `block`: a row was deleted, added,
   replaced or changed after the approval.
4. **A package.** The next row, then the following ones as long as they name the same per-row
   file (or none), their sizes (`bytes`) stay within 2 097 152 bytes together, and the package
   within `limit`. When every row names a file of its own, every package is one mail.
5. **Built again.** Template, letterhead, assets, list, mailbox and sender address are read again
   and must give the fingerprint of the approval (`massmail.changed`); template or assets that can
   no longer be used are `massmail.render_failed` without `delivery`. Every mail of the package is
   built again from them and the row: its hash must equal the `partsHash` checked before the
   approval, and it must name the per-row file stored at the row and the same attachments as the
   first mail of the package (`massmail.changed`, with `delivery` and `line`); a row that can no
   longer be built is `massmail.render_failed` (422). Either way nothing is handed over. After
   about two seconds the package ends with the mails built so far, at least one.
6. **The call.** One `mail:sendRendered` in the caller's identity with the mailbox, `campaign`
   (the id of the mailing), `fromName`, `replyTo`, the header `X-SES-CONFIGURATION-SET` when
   `sesConfigurationSet` is set, `attachments` (the mailing's attachments sorted by name, then
   the package's file) and one item per row with `key` the id of the row. `mail` then holds one
   `mail:Mail` per row with `campaign` and `campaignKey` (the row's id). An error of the call is
   passed on unchanged. `mail` reads the attachments by their ids during the call; afterwards
   every attachment must still be at the version it was hashed at, else the call fails with
   `massmail.changed` (`asset`) and the mails queued in it are discarded with the order. This
   check relies on the kernel's database running at the isolation level READ COMMITTED (the
   default of PostgreSQL, and the kernel sets no other): every read of the order sees what other
   orders committed until then, so a file replaced while `mail` reads it shows as a new version.
7. **All or nothing.** The call and the module's own bookkeeping are one order of the kernel:
   either the mails are queued at `mail` and the pointer (`handedSeq`, with `handedAt`) stands
   behind them, or nothing happened. A handed-over row is not written; it stays `rendered`. A
   call writes the mailing and the rows `mail` refused, nothing else.
8. **Results.** An entry `mail` refuses (`{error}`, for example `mail.item_too_large`) makes its
   row `failed` with `error` (`<error_id>: <description>`); the other rows of the package are
   handed over and the pointer moves over the whole package. A failed row is not tried again; the
   filter `handFailed` finds it; it is not sent later, only a new mailing reaches its recipient.
   A key `mail` had queued already (`existing`) counts as handed over, whatever has become of
   that mail since; its result names the mail queued first and its `sendStatus` (`queued`,
   `sent`, `failed` or `cancelled`). An answer without one result per entry is
   `massmail.bad_answer` (422) and aborts the order.
9. **The answer.** `handed` counts the rows whose mail is now queued at `mail` (`existing` of them
   were queued before), `failed` the rows refused; `results` holds `{delivery, line, seq}` per row
   with `mail` and `messageId` (and `sendStatus` for an existing one) or `error`. `more` is true
   while `handedSeq` is below `rows`; a call after the last row hands nothing over and does not
   call `mail`.

### Rules for the caller

| Case | Effect | What to do |
|---|---|---|
| `module.timeout`, an error of the kernel, a 5xx | the order is aborted; nothing was written, neither at `mail` nor here | repeat the same call; after two failures halve `limit` (from 20 down) |
| `version.changed`, `order.retry`, `tenant.busy`, `mail.duplicate`, `integrity.not_unique` | a second call ran at the same time, or the kernel was busy | repeat the same call |
| `mail.campaign_not_released` (409) | the mailing is cancelled, or the caller may not read it | do not repeat; check its state and the rights |
| `mail.not_sender` (404) | the caller lost the right to create mails in the room of the mailbox | do not repeat; give `mail:importer` or `mail:clerk` |
| `mail.too_many_items` | should not happen (a package stays within the limits of `mail`) | halve `limit` |
| `massmail.changed`, `massmail.render_failed` | something changed after the approval | do not repeat; put it back, or cancel the mailing. When the rows of a block no longer match (`seq`, `block`), cancel |
| `massmail.not_readable` | the caller cannot read the mailbox (the kernel answered `rights.denied` or `object.not_found`; any other error of the kernel passes unchanged) | do not repeat; give read on the mailbox (`mail:mailboxUser`) |
| `massmail.bad_answer` (422) | the answer of `mail` does not fit the request; the order is aborted | do not repeat; check the version of `mail` |
| `{error}` of an entry | that row is `failed`, the others are handed over | nothing; the row is in `handFailed` |
| `massmail.not_dispatcher`, `massmail.not_approved`, other 4xx | the order is aborted | do not repeat |

Repeating is safe: a repeated call picks the same rows with the same keys, and `mail` never
queues a key twice. Two loops side by side cannot hand a row over twice either: the later order
fails at the key at `mail` or at the version of the mailing and is discarded as a whole. With one
file per recipient every package is one mail, and a loop by hand hands over one mail per call.

### Rights the approver needs

| Where | Profile | Why |
|---|---|---|
| `massmail` | `massmail:approver` | to approve; the hand-over reads the mailing as `reader`, which `approver` includes |
| `mail` | read on the mailbox (`mail:mailboxUser`) | the sender address |
| `mail` | `mail:importer` or `mail:clerk`, **assigned at the room of the mailbox** | to create mails in the room of the mailbox; `approve` checks the right first (`massmail.not_sender`) |

`mail` reads the mailing and the attachments in the approver's identity. It also reads the room of
the mailbox in that identity, and the kernel names a room only to an account that holds an
assignment lying in it (or may read the room itself). Assigned without a room, `mail:importer`
lets `approve` pass, but every `sendBatch` then fails with `mail.not_a_mailbox` ("the mailbox has
no room"); assign it at the mailbox's room (`POST /v1/assignments` with `room`, the room
`createMailbox` answered).

### What the approval guarantees, and to whom

Towards everyone but the person who approved: after the approval nobody changes recipients or
content, and `sendBatch` hands over only what was approved. The person who approved is the
dispatcher of the campaign at `mail`, and `mail` checks only the mailing's status and dispatcher
at `sendRendered`; that person could call `mail:sendRendered` for the campaign directly with
content of their own, as their profile at `mail` lets them send mails from the mailbox anyway.
That is the boundary of the contract with `mail`, not a way around the approval: it is the person
who approved who acts. Such mails come back as `existing` when they carry the key of a row.

## Hooks

| Type | On | Operation |
|---|---|---|
| `massmail:Mailing` | create, update; link and unlink of `mailbox` and `letterhead` | `checkMailing` (before) |
| `massmail:Delivery` | create, update, delete (also attach and detach of the type); link and unlink of `mailing` | `checkRow` (before) |
| `massmail:Approval` | update, delete | `checkApproval` (before) |
| `massmail:Approval` | create (also attach of the type) | `checkApproval` (commit) |

`checkMailing` lets the carrier `system` through. For everyone else: a new mailing (also the
mailing's type attached to an object that is no mailing yet) is a `draft` and must name the caller
in `createdBy`; a type attached to an object that is a mailing already (a subtype of the mailing),
which the kernel runs as a create, is a change of that mailing and follows the rules of an update
below; the state
attributes (`status`, `createdBy`, `renderedHash`, `checkedSeq`,
`approvedBy`, `approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`,
`loaded`, `listOptions`, `handedSeq`, `handedAt`, `generator`) cannot be written; `fourEyes`
cannot be switched off; an approved or cancelled mailing, its mailbox and its letterhead cannot
change (`massmail.mailing_fixed`); `maxMailSizeKb` stays within 1 to 2048 on every write
(`massmail.bad_params`), and so do `fromName` and `replyTo` within the rule of `mail`; while the
list is being loaded, `toColumns`, `ccColumns`, `bccColumns`, `skipColumn` and `attachmentColumn`
cannot change (`massmail.loading`). The kernel files a value under the type that defines the
attribute, also when an operation gives it under the key of a subtype or another type of the
object; so the hook reads the values under every type key of the operation (and those of an
`attach`), and an attribute of the mailing under another key counts as one of the mailing. The
module does not see the catalog and cannot tell a subtype of the mailing from another type of the
object: an object that is a mailing should carry no other type with attributes named like the
mailing's (`name`, `status`, `subject`, `rows`, …), whose changes the hook would refuse as changes
of the mailing.

`checkRow` lets the carrier `system` through and refuses everyone else, in every state of the
mailing (`massmail.module_only`), also when someone links a row to another mailing or unlinks it. A row is a part of its mailing, and on kernel 0.12 the rights on
the mailing reach its rows; without the hook an author could change, delete or add rows. Rows are
created by `loadRecipients` and written by `renderBatch` and `sendBatch`; none is
deleted on its own. Rows deleted together with their mailing run no hooks, so deleting a mailing
deletes its rows. See [who writes what](../architecture.md#who-writes-what).

`checkApproval` keeps the approvals the module's. Changing or deleting one is refused to everyone
but the carrier (`massmail.module_only`). An approval is created by `approve` in the approver's
identity, so its creator tells nothing; instead the hook runs at the end of the order that creates
it and reads, as the carrier, the mailing it names (`mailingId`): the mailing must be `approved`
by the account of the order, with `approvedAt` equal to the approval's `at` and `renderedHash`
equal to its `fingerprint`, the approval must refer to that mailing, and it must be the mailing's
only approval. Only the module writes that state of a mailing, so an approval created any other
way fails: before `approve` the mailing is not approved, after it there is one already.

None of the hooks can be called as an operation (`hookOnly`).

### Known limits

Some operations of the kernel on a mailing run none of these hooks. None of them lets anything
that was not approved reach a recipient; each either fails closed or changes nothing the mails are
built from:

- **Detaching `massmail:Mailing`.** The object is no mailing any more: `sendBatch` hands nothing
  more over and `mail` no longer finds an approved mailing for the campaign. Attaching the type
  again makes a new draft under the rules of a create, but the rows of the old mailing stay
  linked to the object: once a list is loaded again, its rows are no longer numbered each once,
  and `approve` refuses. Create a new mailing instead.
- **`move`, `place` and `remove`.** They change the rooms a mailing lies in, and with them who may
  read or write it; they write no value. A mailing the person who approved can no longer read is
  not handed over until that is undone.
- **`content`.** The content of a mailing is its stored list. Replacing it while the list is being
  loaded makes the next `loadRecipients` fail (`massmail.changed`, against `listSha256`); once the
  list is loaded the content is not read again: the mails are built from the rows, which are
  fixed and part of the approval.

## Filters

| Filter | Type | Selects |
|---|---|---|
| `renderFailed` | `massmail:Delivery` | Rows whose mail could not be checked |
| `handFailed` | `massmail:Delivery` | Rows `mail` refused at the hand-over (`error` says why) |

## Errors

Every error is JSON with `error_id`, `description`, `params` and a `hint` that names the next step.

| HTTP | Codes |
|---|---|
| 400 | `massmail.bad_params` (a parameter is missing or wrong; `params.param` names it), `massmail.unknown_operation` (no operation of that name; the hint lists them) |
| 404 | `massmail.not_a_mailing`, `massmail.not_readable`, `massmail.no_line`, `massmail.not_dispatcher` (`sendBatch` by an account that is not the mailing's `dispatcher`) |
| 409 | `massmail.not_draft`, `massmail.already_loaded`, `massmail.changed` (also: rows, the parts of a row or the sender address differ from what was approved), `massmail.count_mismatch`, `massmail.not_approvable`, `massmail.four_eyes`, `massmail.no_rows`, `massmail.render_failed_rows`, `massmail.mailing_fixed`, `massmail.loading` (the list is not loaded completely, or a column it depends on is changed while loading), `massmail.module_only` (someone but the module creates, changes or deletes a row, changes or deletes an approval, or creates one that does not fit its mailing), `massmail.not_approved` (`sendBatch` on a mailing that is not approved or has no single approval of its fingerprint), `massmail.not_sender` (`approve` by a person who may not create mails in the room of the mailbox), `massmail.human_required` (only a person approves) |
| 422 | `massmail.bad_list`, `massmail.bad_rows`, `massmail.missing_columns`, `massmail.bad_template`, `massmail.render_failed` (also: a row, the template or the assets can no longer be built at the hand-over), `massmail.too_large`, `massmail.too_many_rows`, `massmail.too_many_parts` (more than 500 assets, or more than 8 MiB of assets), `massmail.no_sender`, `massmail.bad_address`, `massmail.no_recipient`, `massmail.bad_answer` (the answer of `mail` does not fit the request) |

The kernel passes on only these four statuses from module code; every error of the module has
one of them.

`massmail.not_rendered` is declared with its status and not raised. A refused right is the
kernel's `rights.denied`. Errors of the kernel and of `mail` are passed on unchanged, among them
`module.timeout` (the call ran longer than 10 seconds and wrote nothing),
`module.content_too_large` (a list or asset above 16 MiB), `mail.not_sender` (the caller lost the
right to create mails at the mailbox) and `mail.campaign_not_released` (the mailing is not
approved, or the caller is not its dispatcher).

## Planned interface (next milestone)

**Planned (next milestone):** everything in this section is specified and not built. Names and
numbers can still change until it is. The reasons are in
[architecture](../architecture.md#next-milestone) and in the
[decisions](../decisions/README.md).

### Operations

| Operation | Parameters | Result | Against what is built |
|---|---|---|---|
| `approve` | `id`, `count`; optional `autoSend` (default true) | `{mailing, approved, dispatcher, generator?}`; also creates the generator | changed (today `autoSend: true` is refused) |
| `sendBatch` | `id`; optional `limit`, `giveUp`, `resume` | as built; at a cancelled mailing it cancels up to 50 mails at `mail` instead: `{mailing, status, cancelled, more}` | changed |
| `cancel` | `id` | first call as built; every further call cancels up to 50 mails at `mail` (`mail:cancelCampaign`): `{mailing, status, cancelled, more}` | changed |
| `progress` | `id`; optional `mails` | as built, plus `generator?`; with `mails: true` also the mails at `mail` by sending state | changed |

### The generator

`approve` creates a generator of the kernel in the approver's identity that calls `sendBatch {id}`
once a minute and removes itself when every row is handed over or the mailing is cancelled. With
`autoSend: false` there is none and the approver calls `sendBatch` in a loop, as now; both may run
side by side. After three failed runs in a row the kernel lets a generator rest: the approver then
calls `sendBatch` by hand and wakes it with `resume: true`. When `limit: 1` fails twice,
`giveUp: true` marks that one row as `failed` and moves the pointer on. Until then `giveUp` and
`resume` are refused unless `false` (`massmail.bad_params`).

### Stopping in two steps

The first `cancel` stays as built. Every further `cancel`, and `sendBatch` at a cancelled mailing
(the generator), cancels up to 50 mails still queued at `mail` per call; the caller repeats while
`more` is true, and on `version.changed` repeats the same call.

### Breaking changes against 0.1.0

This state of the module is `0.2.0`; `0.1.0` was the version with its own sending queue. A client
or drone written against `0.1.0` breaks at these points. All are built already except the second
half of 7.

1. `sendJob` and `sent` are gone, with the filters `needsSend` and `readyToSend` and the profile
   `massmail:dispatcher`. A sending drone needs only the access the `mail` module gives it.
2. `recordEvent`, `massmail:Event`, the profile `massmail:eventSink`, the filters `bounced` and
   `complained` and the attributes `outcome` and `outcomeAt` are gone; events are the business of
   the module `mail-ses`.
3. `approve` no longer queues and no longer returns `queued` and `left`; it is called once, sets
   the approver as `dispatcher`, and needs the right to create mails at the mailbox.
4. `loadRecipients` must be called until `left` is 0; one call loads at most 40 rows. The rows are
   numbered in the order of the file they name, not of the list.
5. `renderBatch`: a smaller limit (at most 25), no stored message, the restart is a call of its
   own, and `left` counts the rows after the pointer `checkedSeq`.
6. `preview` returns no `eml` and no `rcpt`; recipients come as `to`, `cc`, `bcc`; an image
   reports `bytes` (its length), the mail its `size`.
7. `cancel` answers `{mailing, status, handedSeq, more}` instead of `{mailing, cancelled, left}`
   and writes no rows; once cancelling at `mail` is built it must be repeated while `more` is
   true to cancel the mails already handed over.
8. `massmail:Delivery` has no content, no `rcpt` and no sending state: the statuses `queued`,
   `sent` and `cancelled` and the attributes `messageId`, `queuedAt`, `retryAfter`,
   `sendAttempts`, `sendError`, `smtpResponse` and `sentAt` are gone. The mail and its state are
   at the `mail:Mail` with `campaign` (the mailing) and `campaignKey` (the row). Rows can be
   written by the module only (`checkRow`).
9. `massmail:Approval` refers to its mailing with a plain reference, no longer as a part: its
   rights come from its room only, and it stays when the mailing is deleted (`mailingId`). It
   carries `rowHashes`, and only the module creates, changes or deletes one (`checkApproval`).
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
    `massmail.not_event_sink` are gone; `massmail.loading`, `massmail.module_only`,
    `massmail.not_sender` and `massmail.bad_answer` are new. `massmail.human_required` has the
    status 409 and `massmail.too_many_parts` 422.
19. A mailing created past `createMailing` must name its author in `createdBy`; `fromName` and
    `replyTo` are checked as `mail` takes them; the assets of a mailing and its letterhead hold at
    most 8 MiB together.
18. There is no migration of data: mailings of version 0.1.0 are cancelled or deleted before the
    update.
