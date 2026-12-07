# Operations, hooks, filters and errors

The operations run in the caller's identity (`POST /v1/modules/massmail/ops/<op>` with a JSON
body and a bearer token). Steps marked *(system)* write as the module's carrier `system` after the
operation checked the caller. The declaration is [`i3cm/module.ts`](../../i3cm/module.ts), the code
[`ops/logic/src`](../../ops/logic/src). Files travel only through upload ids of the kernel: upload
first (`POST /v1/uploads`), then pass the handle. [walkthrough.md](walkthrough.md) shows every
call with `curl`.

The first part of this page is what is on `main`. The interface specified for the next milestone
is in [Planned interface](#planned-interface-next-milestone) at the end.

## Operations

| Operation | Parameters | Result |
|---|---|---|
| `createMailing` | `name`, `mailbox` (id of a `mail:Mailbox`), `subject`, `body`, and `toColumns` or `to` (at least one of the two must name a To address); optional `letterhead`, `room`, and every other template and recipient attribute of [`massmail:Mailing`](types.md#massmailmailing) | `{mailing, fields}`: the new mailing (`draft`) and the columns the template uses |
| `loadRecipients` | `id`, `upload`; optional `filename` (default `recipients.csv`), `mediaType`, `format` (`csv`, `xlsx`, `ods`, `json`; else from name and type), `delimiter`, `sheet` | `{mailing, rows, skipped, columns, fields}` *(system: one delivery per row)* |
| `preview` | `id`; optional `line` (of the list) or `row` (an object of column → value). With neither, the first line of the loaded list | `{subject, html, text, eml, rcpt, bytes, warnings}` (`eml` base64); nothing is stored |
| `renderBatch` | `id`; optional `limit` (default 50, at most 150) | `{mailing, rendered, failed, left}`, and `restarted: true` when the call started over; call until `left` is 0 *(system)* |
| `progress` | `id` | `{mailing, status, rows, deliveries}` with the number of deliveries per status |
| `approve` | `id`, `count` (the number of built mails the caller checked) | `{mailing, queued, left, approved}`: creates the approval in the caller's identity, queues up to 500 deliveries *(system)*; `approved` is the number of mails approved. Called again on an approved mailing it queues the next 500 and answers `{mailing, queued, left}`; call until `left` is 0 |
| `cancel` | `id` | `{mailing, cancelled, left}`; the mailing and up to 500 unsent deliveries per call become `cancelled` *(system)*; call until `left` is 0 |
| `sendJob` | `id` of a queued delivery | `{eml, rcpt, mailbox, messageId}` for the sending drone (`eml` base64) |
| `sent` | `id`, `status` (`sent` or `done`, `failed`, `retry`); optional `at`, `error`, `smtpResponse` | `{delivery, status, sendAttempts}` *(system)* |
| `recordEvent` | `delivery`, `kind`, `eventKey`; optional `at`, `subType`, `recipients`, `diagnostic`, `messageId` | `{event, delivery, outcome}`, or `{event, delivery, duplicate: true}` for a report recorded before *(system)* |

Notes:

- **`createMailing`** refuses a mailing without `toColumns` and without `to`
  (`massmail.bad_params`, `param: "toColumns"`). `body` must be a string; `maxMailSizeKb` is 1 to
  40960 (see [limits](../architecture.md#limits) for why 16384 is the practical maximum).
- **`loadRecipients`** works only on a `draft` that has no list yet; a second list needs a new
  mailing. A list with any unusable line is refused as a whole and the error names the lines
  (`massmail.bad_rows`, the first 20). The caller needs write on the mailing.
- **`preview`** takes `row` when both `row` and `line` are given. A `line` that is not in the list,
  or no parameter before a list is loaded, is `massmail.no_line`.
- **`renderBatch`** starts over when anything the mails are built from changed since the last
  batch (template, letterhead, assets, list, mailbox): it sets every built or failed delivery back
  to `pending` in the same call, then builds the first batch, and says so with `restarted: true`.
- **`approve`** is accepted only from an account of a person (`base:PersonAccount`) who may
  create a `massmail:Approval`, and only when every row is built, none failed, the fingerprint is
  unchanged and `count` matches. With `fourEyes` the author is refused. `count` is needed for the
  first call only.
- **`sent`** is accepted only for a queued delivery the caller may write: the profile
  `dispatcher` grants write only on queued deliveries. A `retry` keeps the delivery queued and
  sets `retryAfter` from the module's clock, not the drone's: 1, 2, 4 … minutes after the first,
  second, third … report, at most 6 hours. The module counts the reports (`sendAttempts`) but sets
  **no upper limit**: a delivery stays queued until the drone reports `sent` or `failed`. A drone
  must give up by its own rule.
- **`recordEvent`** needs the profile `eventSink`. It checks the right at the delivery before it
  checks that the delivery exists, so a delivery that was deleted or that the caller cannot see is
  answered with `massmail.not_event_sink`, not `massmail.not_a_delivery`
  (see [ses-events.md](ses-events.md#known-problem-a-deleted-delivery-stops-the-reader)). The
  strongest outcome wins: `complained` over `bounced` over `delivered`; a permanent bounce and a
  reject count as `bounced`, a transient bounce sets no outcome. "Once per `eventKey`" is a query
  before the write, not a unique key: two calls at the same moment can both record.

## Hooks

| Type | On | Operation |
|---|---|---|
| `massmail:Mailing` | create, update; link and unlink of `mailbox` and `letterhead` | `checkMailing` (before) |

`checkMailing` lets the carrier `system` through. For everyone else: a new mailing is a `draft`
created by the caller; the state attributes (`status`, `createdBy`, `renderedHash`, `approvedBy`,
`approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`) cannot be written;
`fourEyes` cannot be switched off; an approved or cancelled mailing, its mailbox and its
letterhead cannot change (`massmail.mailing_fixed`). `checkMailing` cannot be called as an
operation.

No hook guards deliveries and events: see
[who writes what](../architecture.md#who-writes-what) for what the profiles `dispatcher` and
`eventSink` can write past the operations.

## Filters

| Filter | Type | Selects |
|---|---|---|
| `needsSend` | `massmail:Delivery` | Queued deliveries; also the condition of the `dispatcher` write right |
| `readyToSend` | `massmail:Delivery` | Queued deliveries whose `retryAfter` is over (uses `now()`: poll it) |
| `renderFailed` | `massmail:Delivery` | Rows whose mail could not be built |
| `bounced`, `complained` | `massmail:Delivery` | Deliveries the provider reported as bounced or complained about |

## Errors

Every error is JSON with `error_id`, `description`, `params` and a `hint` that names the next step.

| HTTP | Codes |
|---|---|
| 400 | `massmail.bad_params` (a parameter is missing or wrong; `params.param` names it), `massmail.too_many_parts` (more than 500 assets), `massmail.unknown_operation` (no operation of that name; the hint lists them) |
| 403 | `massmail.human_required` (only a person approves) |
| 404 | `massmail.not_a_mailing`, `massmail.not_a_delivery`, `massmail.not_readable`, `massmail.no_line`, `massmail.not_dispatcher`, `massmail.not_event_sink` |
| 409 | `massmail.not_draft`, `massmail.already_loaded`, `massmail.not_rendered`, `massmail.not_queued`, `massmail.changed`, `massmail.count_mismatch`, `massmail.not_approvable`, `massmail.four_eyes`, `massmail.cancelled`, `massmail.no_rows`, `massmail.render_failed_rows`, `massmail.mailing_fixed`, `massmail.not_approved` |
| 422 | `massmail.bad_list`, `massmail.bad_rows`, `massmail.missing_columns`, `massmail.bad_template`, `massmail.render_failed`, `massmail.too_large`, `massmail.too_many_rows`, `massmail.no_sender`, `massmail.bad_address`, `massmail.no_recipient` |

`massmail.not_rendered` is declared with its status but no operation raises it. A refused right is
the kernel's `rights.denied`. Errors of the kernel are passed on unchanged,
among them `module.timeout` (the call ran longer than 10 seconds and wrote nothing) and
`module.content_too_large` (a mail, list or asset above 16 MiB).

## Planned interface (next milestone)

**Planned (next milestone):** everything in this section is specified and not built. Nothing of it
is on `main`; names and numbers can still change until it is. The reasons are in
[architecture](../architecture.md#next-milestone) and in the
[decisions](../decisions/README.md).

### Operations

| Operation | Parameters | Result | Against today |
|---|---|---|---|
| `createMailing` | as today, without `onBehalfOf`; `maxMailSizeKb` 1 to 2048 (default 2048) | `{mailing, fields}` | changed |
| `loadRecipients` | first call: `id`, `upload` and the reading options as today; following calls: `id` only | `{mailing, rows, loaded, left, skipped, columns, fields}`; creates at most 40 rows per call, call until `left` is 0 | changed |
| `preview` | `id`; optional `line` or `row` | `{subject, html, text, images, to, cc, bcc, attachments, size, warnings}`; no `eml`, because the message is written by `mail` | changed |
| `renderBatch` | `id`; optional `limit` (default 25, at most 50) | `{mailing, rendered, failed, left}`. It checks every row and stores no message. After a change it first only resets rows, 50 per call: `{restarted: true, reset, left}` | changed |
| `approve` | `id`, `count`; optional `autoSend` (default true) | `{mailing, approved, dispatcher, generator?}`. Sets `dispatcher` to the approver's account and creates the generator; queues nothing. A second call is `massmail.not_approvable` | changed |
| `sendBatch` | `id`; optional `limit` (default 20, at most 50), `giveUp`, `resume` | `{mailing, status, handed, existing, failed, handedSeq, rows, more, results}`; hands the next rows to `mail:sendRendered` | **new** |
| `cancel` | `id` | first call: `{mailing, status: "cancelled", handedSeq, more}`, writes only the mailing; every further call cancels up to 50 mails at `mail` (`mail:cancelCampaign`): `{mailing, status, cancelled, more}` | changed |
| `progress` | `id`; optional `mails` | `{mailing, status, rows, loaded, handedSeq, dispatcher, generator?, deliveries, handed}`; with `mails: true` also the mails at `mail` by sending state | changed |
| `sendJob`, `sent`, `recordEvent` | | | **removed** |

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

- **Profiles:** `dispatcher` and `eventSink` are removed. `reader`, `author`, `approver` stay; no
  right carries a condition any more.
- **Hooks:** `checkMailing` also guards the new state attributes. New `checkRow` on
  `massmail:Delivery`: only the module changes a row (`massmail.module_only`).
- **Filters:** `needsSend`, `readyToSend`, `bounced` and `complained` are removed, `renderFailed`
  stays, new `handFailed` (rows whose hand-over failed).

### Errors

| Code | HTTP | When |
|---|---|---|
| `massmail.not_sender` | 409 | `approve` by a person who may not create mails in the room of the mailbox |
| `massmail.not_dispatcher` | 404 | `sendBatch` by an account that is not the mailing's `dispatcher` |
| `massmail.not_approved` | 409 | `sendBatch` on a mailing that is not approved or has no approval of its fingerprint |
| `massmail.changed` | 409 | the sender, a row or the parts of a row differ from what was approved; the list changed while loading; rows are missing |
| `massmail.render_failed` | 422 | a row can no longer be built at hand-over |
| `massmail.loading` | 409 | `renderBatch` or `approve` before the list is loaded completely |
| `massmail.not_approvable` | 409 | `approve` on a mailing that is not a `draft`, also one approved already |
| `massmail.module_only` | 409 | someone but the module changes a row |
| `massmail.bad_answer` | 502 | the answer of `mail` does not fit the request |
| `massmail.not_queued`, `massmail.cancelled` | | removed with `sendJob` and `sent` |

Errors of `mail` come through unchanged, among them `mail.not_sender` (the caller lost the right
to create mails at the mailbox) and `mail.campaign_not_released` (the mailing is not approved, or
the caller is not its dispatcher).

### Breaking changes against today

A client or drone written against `main` breaks at these points:

1. `sendJob` and `sent` are gone, with the filters `needsSend` and `readyToSend` and the profile
   `massmail:dispatcher`. A sending drone needs only the access the `mail` module gives it.
2. `recordEvent`, `massmail:Event`, the profile `massmail:eventSink`, the filters `bounced` and
   `complained` and the attributes `outcome` and `outcomeAt` are gone; events are the business of
   the module `mail-ses`.
3. `approve` no longer queues and no longer returns `queued` and `left`; it is called once.
4. `loadRecipients` must be called until `left` is 0; one call no longer loads the whole list.
5. `renderBatch`: smaller limits (25, at most 50), no stored message, the restart is a call of its
   own.
6. `preview` returns no `eml` and no `rcpt`; recipients come as `to`, `cc`, `bcc`.
7. `cancel` writes no rows and must be repeated while `more` is true to cancel the mails already
   handed over.
8. `massmail:Delivery` has no content and no sending state: the statuses `queued`, `sent` and
   `cancelled` and the attributes `messageId`, `queuedAt`, `retryAfter`, `sendAttempts`,
   `sendError`, `smtpResponse` and `sentAt` are gone. The mail and its state are at the
   `mail:Mail` with `campaign` (the mailing) and `campaignKey` (the row).
9. `onBehalfOf` is refused: `mail` writes the `Sender` header itself.
10. `maxMailSizeKb` is at most 2048, and the size counted is that of the encoded parts handed to
    `mail`, not of a finished message.
11. SVG images are refused at their row instead of being converted to PNG.
12. There is no migration of data: mailings of the current state are cancelled or deleted before
    the update.
