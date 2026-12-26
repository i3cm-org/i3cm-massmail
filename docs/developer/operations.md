# Operations, hooks, filters and errors

The operations run in the caller's identity (`POST /v1/modules/massmail/ops/<op>` with a JSON body
and a bearer token). Steps marked *(system)* write as the module's carrier `system` after the
operation checked the caller. The declaration is [`i3cm/module.ts`](../../i3cm/module.ts), the code
[`ops/logic/src`](../../ops/logic/src). Files travel only through pickup tickets of the kernel: send
the file with an upload token (`POST /v1/upload-tokens`), then pass the ticket (`tk_…`), as `upload`
to `acceptList` and as `ticket` to the kernel's `content` operation.
[walkthrough.md](walkthrough.md) shows every call with `curl`.

The module sends nothing. It prepares one finished mail per row of the list at the module `mail`
(`mail:compose`), a person approves, and the module gives every mail the order to send
(`mail:SendOrder`); `mail` sends them. The state of a mailing is no attribute: it follows from the
subtypes attached to it, see [the state](#the-state-of-a-mailing).

## Operations

| Operation | Parameters | Result |
|---|---|---|
| `createMailing` | `name`, `mailbox` (id of a `mail:Mailbox`), `subject`, `body`, and `toColumns` or `to` (at least one of the two must name a To address); optional `letterhead`, `room`, and every other template and recipient attribute of [`massmail:Mailing`](types.md#massmailmailing) | `{mailing, fields}`: the new mailing (a draft) and the columns the template uses |
| `acceptList` (also under the name `loadRecipients`) | `id`, `upload`; optional `filename`, `mediaType`, `format` (`csv`, `xlsx`, `xls`, `ods`, `json`; else from name and type), `delimiter` (one character), `sheet` | `{mailing, list, state, prepared}`: [takes the list in](#taking-a-list-in) and attaches `massmail:Preparing` *(system)*. `prepared: true` says that a small list was prepared within the call |
| `prepare` | `id` | `{mailing, state}`: asks for the preparation of a draft with a list again, also after an error of the list *(system)* |
| `stepPrepare` | `id`; optional `tx`, `portion` | `{more, tx, portion, progress}`: the next portion of the [preparation](#preparing) *(system)*; see [the step contract](#the-step-contract) |
| `failPrepare`, `failStep` | `id`; optional `tx`, `kind` (`retry` or `failed`), `error` | `{rolledBack: false}`: the drone reports a failed portion; the module counts nothing, see [failures](#failures) |
| `preview` | `id`; optional `line` (of the list) or `row` (an object of column → value). With neither, the first row of the list | `{subject, html, text, images, to, cc, bcc, attachments, file, size, warnings, fingerprint}` (`fingerprint` that of the prepared mails, `null` before a preparation); nothing is stored |
| `progress` | `id` | [the state](#progress) of the mailing, its numbers, the last work and the task |
| `skip` | `id`, `line`; optional `reason` (at most 200 characters, default `author`) | `{mailing, line, skipped: true, changed, state}`: [leaves a row out](#leaving-rows-out) of a prepared mailing; its mail is deleted *(system)* |
| `unskip` | `id`, `line` | `{mailing, line, skipped: false, changed, state}`, with `error` when the row cannot be built: [takes a row in again](#leaving-rows-out) and stores its mail *(system)* |
| `discard` | `id`; optional `then` (`draft`, default; `prepare`; `delete`), `probe` (`true`: write nothing, only ask) | `{mailing, state}`: starts [removing the prepared mails](#discarding) *(system)*; refused with `massmail.referenced` while [live references](#references-protect-what-is-deleted) point to what it would delete. With `probe: true`: `{mailing, probe: true, allowed, blockers, total, moreHidden}` (and `more: true` when it asked about a sample only), nothing written. At a mailing of an older version the upgrade left waiting (not approved) it tries that mailing once more as the upgrade does and brings it over (`then` does not apply); while it still waits it answers `{mailing, state: "upgrade_pending", upgradeWaiting}`. With `probe: true` there it writes nothing either and answers `{mailing, probe: true, state: "upgrade_pending", allowed, blockers, total, moreHidden}` for its rows and the mails of its campaign that never went out (a cancelled one is closed as it is and deletes nothing: nothing in the way) |
| `stepDiscard` | `id`; optional `tx`, `portion` | `{more, tx, portion, phase}`: the next step of discarding *(system)*; the last answer carries `phase: "done"` and `then` |
| `approve` | `id`, `count` (the number of mails that will go out), `fingerprint` (`Prepared.fingerprint` as shown) | `{mailing, approval, state}`: the [approval](#approving) of a person (the operation is declared `humanOnly`); creates the `massmail:Approval` in the caller's identity and attaches `massmail:Approved` and `massmail:HandOver` *(system)* |
| `stepHandOver` | `id`; optional `tx`, `portion` | `{more, tx, portion, progress}`: the next portion of the [hand-over](#handing-over) *(system)* |
| `stop` | `id`; optional `final` (`true` or `false`, default `false`) | `{mailing, state}`: attaches `massmail:Stopping` in the caller's identity, or sets `final` at one that hangs; see [stopping](#stopping-resuming-and-ending) |
| `resume` | `id` | `{mailing, state}`: detaches `massmail:Stopping` in the caller's identity |
| `stepCancel` | `id`, optional `portion` | `{more, tx, portion, cancelled}` (and `unsent` once mails never handed over are being deleted): one section of ending a mailing *(system)*; every call may be repeated |
| `confirmClose` | `id` | `{mailing, closedAt, closedBy}`: the author confirms [the closing task](#tasks) of a closed mailing; the module ends the task and writes `Closed.closedAt` and `closedBy` *(system)*. The hourly check freezes the mailing afterwards |
| `watch` | optional `max` (the most mailings the run writes; at most 200, the default) | the module's [hourly check](#the-hourly-check-watch), run by the kernel as the carrier `system`; anyone else gets `massmail.module_only`. Answers `{visited, closed, frozen, tasks, ended, left, unfreezable, unconfirmed}` |
| `watchUpgrade` | none | the schedule (every five minutes, one mailing per run) for the mailings of an older version [the upgrade](#the-upgrade-from-030) left waiting, run as the carrier `system`; anyone else gets `massmail.module_only`. Answers `{migrated, waiting}` |

`upgradeStock` and the handlers of the hooks are operations too, marked `hookOnly`: no request
starts them. `renderBatch`, `sendBatch`, `cancel` and `acknowledge` of earlier versions are gone
and answer `massmail.unknown_operation`; see
[breaking changes](#breaking-changes-against-030).

Notes:

- **`createMailing`** refuses a mailing without `toColumns` and without `to`
  (`massmail.bad_params`, `param: "toColumns"`). `body` must be a string; `maxMailSizeKb` is 1 to
  2048 (default 2048), because `mail` takes at most 2 MiB per mail. `onBehalfOf` is refused
  (`massmail.bad_params`). The mailbox must give a sender address: the first of `sendFrom`,
  `smtpAccount` and `account` that is set, and it must be an address (`massmail.no_sender`).
  `replyTo` holds plain addresses only (no `Name <address>`), `fromName` is one line without
  control characters and at most 2000 characters (`massmail.bad_params` with `param`). The hook
  `checkMailing` applies the same rules to every later write. The template and the letterhead are
  checked before anything is stored (`massmail.bad_template`, `massmail.not_readable`).
- **Values and addresses.** Values of a row are trimmed; line breaks inside a cell are kept
  (`\r\n` and `\r` become `\n`), tabs become spaces, other control characters are removed. An
  address cell is made one line, then split at `,` and `;`; each part is bare or `Name <address>`,
  of which only the address is kept. An address is what `mail` takes: exactly one `@` with
  something on both sides, printable ASCII only, none of `<>,;:"()[]\`.
- **`preview`** takes `row` when both `row` and `line` are given. A `line` that is not in the
  list, or no parameter before a list is taken in, is `massmail.no_line`; an error of the list as a
  whole comes back under its own code. `size` is counted as `mail` counts it: the base64 length
  (4·⌈n/3⌉ bytes) of HTML, text, images and attachments. `images` lists `cid`, `filename`,
  `mediaType` and `bytes` of each inline image; `attachments` the file names as the recipient sees
  them; `file` the per-row file the row names. An error of the row (see [preparing](#preparing))
  comes back as the error of the call, so `preview` with the line of a faulty row tells why it
  fails.
- **Assets.** Every call that builds mails (`preview`, `acceptList` with a small list,
  `stepPrepare`) reads and hashes all assets of role `asset` and `attachment` of the mailing and
  its letterhead. They may hold at most 8 MiB together, and a mailing or letterhead at most 500
  assets (`massmail.too_many_parts`). A per-row file (role `file`) is read only for the rows that
  name it.
- **Reading a mailing.** The operations a person calls read the mailing in the caller's identity.
  A caller who cannot read it gets `massmail.not_a_mailing`; one who can read the mailing but not
  its mailbox gets `massmail.not_readable` (ask for `mail:mailboxUser`).

## The state of a mailing

The state follows from the subtypes attached to the mailing, read in this order; the first line
that applies counts. `progress` names it as `state`.

| `state` | Subtypes | Meaning |
|---|---|---|
| `closed` | `massmail:Closed` | Done: all mails are out (`reason: "sent"`) or the mailing was ended (`reason: "ended"`) |
| `ending` | `massmail:Stopping` with `final` | Stopped for good; the mails not yet sent are being withdrawn |
| `stopped` | `massmail:Stopping` | The campaign at `mail` is paused |
| `handover_failed` | `massmail:HandOver` with `massmail:HandOverFailure` | The hand-over failed for good |
| `handing_over` | `massmail:Approved` and `massmail:HandOver` | Approved; the mails get their order to send |
| `sending` | `massmail:Approved` | Every mail has its order; `mail` sends |
| `discard_failed` | `massmail:Discarding` with `massmail:DiscardingFailure` | Discarding failed for good |
| `discarding` | `massmail:Discarding` | The prepared mails are being removed |
| `prepare_failed` | `massmail:Preparing` with `listError` or with `massmail:PreparingFailure` | The list has an error as a whole, or the preparation failed for good |
| `preparing` | `massmail:Preparing` | The mails are being made |
| `changed` | `massmail:Prepared` whose `input` differs from the inputs now | Prepared, then changed: prepare anew |
| `checked_with_errors` | `massmail:Prepared` with `errorRows` above 0 | Prepared, some rows could not be built |
| `checked` | `massmail:Prepared` | Prepared, ready to approve |
| `draft` | none of these | |

The failure types (`…Failure`) are attached by the kernel, see [failures](#failures).

What may change when:

- The template, the mailbox, the letterhead and the list change in a `draft`, after a failed
  preparation, and in a prepared mailing not yet approved (`checked`, `checked_with_errors`,
  `changed`). A change of a prepared mailing makes it `changed`: the prepared mails no longer fit,
  and `approve` refuses until it is prepared anew (`discard` with `then: "prepare"`).
- While a mailing is prepared or discarded nothing of it changes (`massmail.loading`).
- Once it is approved nothing of it changes, ever (`massmail.mailing_fixed`); it is only stopped,
  resumed and ended.

"Changed" is found by a fingerprint of the inputs (`Prepared.input`): the template attributes
(all but `name` and `fourEyes`), the mailbox, id and version of the letterhead and of the list,
and id and version of every asset of the mailing and of its letterhead. A new version of the
letterhead or of an asset therefore makes every prepared, not yet approved mailing that uses it
`changed`, without any write on the mailing. The fingerprint is taken with the first portion of
the preparation and kept at `Preparing.input`; `Prepared.input` gets that value. So an input
changed while the preparation runs makes the prepared mailing `changed` as well.

## Taking a list in

`acceptList {id, upload}` takes the list behind the pickup ticket in for a draft, or for a
mailing whose preparation failed. It refuses only what the caller can mend:

- no `upload`, an unknown `format`, a `delimiter` of more than one character:
  `massmail.bad_params`;
- no right to write the mailing: `rights.denied`;
- any other state: `massmail.not_draft`, with the state in `params.state`. A prepared mailing is
  discarded first (`discard` with `then: "draft"`);
- a failed preparation whose mails are still there: `massmail.has_deliveries`. Discard them first
  (`discard` with `then: "draft"`, or with `then: "prepare"` to prepare the same list again).

The list becomes an object of its own, a [`massmail:RecipientList`](types.md#massmailrecipientlist)
in the room of the mailing, created in the caller's identity, with the file as content and the
reading options in `options`. The mailing's `list` points to it. The list it pointed to before,
and every other list taken in for the mailing (`mailingId`: older ones, and one left behind by an
`acceptList` that did not finish), is deleted when it is not frozen and nothing else live points
to it (another mailing, a document; see [references](#references-protect-what-is-deleted)); one
still pointed to stays, and that is no error: it is deleted the next time a list is taken in, or
with the mailing, once nothing points to it any more. One still pointed to when the mailing is
deleted stays on its own, with `mailingId`, until whoever holds it lets it go and deletes it. The same holds when a writer links a list directly. Then the module attaches `massmail:Preparing`
*(system)*, at the version of the mailing it read: a mailing that changed its state meanwhile
answers `massmail.not_draft` or the kernel's `version.changed`.

The content of the list is not read at the door: the preparation reads it. A list of at most 25
rows (for a CSV the lines that are not empty, less the header) and 256 KiB is prepared within the
call (`prepared: true`, `state` then `checked` or `checked_with_errors`; with an error of the list
`prepared: false` and `state: "prepare_failed"`). An error of the module's own that fails the portion there
(a broken template, no sender address, too many assets, a mailbox the caller cannot read) does not
fail the call: the list is taken in, the answer names
`prepared: false` and `state: "preparing"`, and the operations drone does the work and reports the
error. Any other error there (of the kernel, of `mail`) fails the call, since a refused call fails
the whole order anyway. Any longer list waits for the operations drone as well
(`state: "preparing"`, `prepared: false`), and so does the rest of a short list once 4 seconds
have passed since the call began (the rows made by then stay, the drone goes on from there). While a failure of an earlier preparation still hangs
on the mailing (the kernel alone takes it off), nothing is prepared within the call.

**A list linked directly.** A writer who links a list to a draft with an order of the kernel, not
through `acceptList` (a file put into the mailing's folder, say), gets the same: the hook
`syncTask` attaches `massmail:Preparing`, and the drone prepares the list. The same holds after a
failed preparation, as long as no mails of the mailing exist.

`prepare {id}` asks for the preparation again: for a draft that has a list, also after an error of
the list was mended at the mailing (a column setting corrected, say). It refuses a mailing without
a list and any other state (`massmail.not_draft`), and a failed preparation whose mails are still
there (`massmail.has_deliveries`: discard them first). A prepared mailing is prepared anew with
`discard` and `then: "prepare"`. `prepare` writes at the version of the mailing it read, as
`acceptList` does.

## Preparing

`stepPrepare` works one portion per call: at most 25 rows, fewer when their mails reach 8 MiB or
once 4 seconds have passed since the call began (but always at least one row); `more: true` goes
on with the next. The kernel bounds the whole order in time (the calls of `mail` with their hooks
and the checks at the end of the order included), so a portion ends after a number of rows, a
size or a time, whichever comes first. The same time counts for a list prepared within
`acceptList`: once it has passed, the rest is left to the operations drone (`prepared: false`).
It reads the mailing and the list *(system)*, and writes in one order the mails of the portion, the position reached (`Preparing.done`, with `total`, `errorRows`,
`skippedRows` and the running fingerprint `digest`) and the progress object.

Each row becomes one mail of the module `mail`:

- The module builds the finished message (`message/rfc822`) itself: `From` the sender address of
  the mailbox with `fromName`, `Reply-To`, the recipients, the subject, the parts, the
  attachments, `Date` the time the mail was prepared, and the `Message-ID`
  `massmail.<mailing id>.<start of the preparation>.<line>@<domain of the sender>`. The start of
  the preparation is `Preparing.since`, its digits only, so a mailing prepared again gets new
  message ids. Blind copies never appear in the message.
- It creates the mail with `mail:compose` *(system)*: `mailbox` the mailbox of the mailing,
  `original` the finished message as `{ticket, sha256}` (the ticket of its upload and the SHA-256
  of its bytes), `to`, `cc` and `bcc` the recipients, `campaign` the id of the mailing, `key` the
  line of the row, `archive` and `sentCopy` false. `mail` stores the message as it is and does not
  build it again. It builds the envelope from the three lists and checks the message: `From` the
  sender address of the mailbox (the display name is free), `To` and `Cc` the addresses of `to` and
  `cc`, no `Bcc` header (`mail.header_mismatch`, 409, `{header, expected, got}`). A prepared mail
  lies in no folder at `mail`; only sending puts it into the sent folder. `mail` stores the mails
  of a campaign only for the account the mailing names as its `dispatcher`: every preparation
  writes the module's carrier there *(system)*. The calls of `mail` and the
  order that writes the rows are one transaction of the kernel: when the order of a portion (or
  of `unskip`) fails, the mails stored in it are gone as well. A key `mail` answers as stored
  before (`existing`) without the row names a mail left from before (stored by an older version
  of the module, for example): the module deletes it and stores the row again; a mail that
  carries this row already counts as done. Only a mail of the key that is sent, frozen, of another campaign or
  carries another row fails the portion (`massmail.key_taken`, 409): discard the mailing and
  prepare it again.
- It attaches [`massmail:Recipient`](types.md#massmailrecipient) to the mail: `mailingId`, `line`,
  `values` (only the columns the mail uses), `partsHash`, `warnings`.

Two kinds of rows become **no mail** (`mail` stores no mail without a finished message). The module
records each as a [`massmail:Row`](types.md#massmailrow) in the room of the mailing, part of it
(frozen and deleted with it), with `mailingId`, `line` and `values`:

- a row marked in the skip column (`Row.skipped` is `column`);
- a row whose mail cannot be built (`Row.error` is `<error_id>: <description>`): a bad
  address (`massmail.bad_address`), no To address (`massmail.no_recipient`), a mail or a per-row
  file above the size limit (`massmail.too_large`), or anything else that keeps this row from
  becoming a mail `mail` would take (`massmail.render_failed`: the template with these values, an
  empty subject, more than 100 recipients or images or 50 attachments, an SVG image, a file the
  row names that is missing).

So every line of the list is recorded exactly once, as a mail or as a `massmail:Row`; the
transaction hook `checkDeliveries` refuses a second record of a line (`massmail.duplicate_line`),
and a prepared, not yet approved mailing whose mails and rows together are not `Prepared.total`
(`massmail.mails_mismatch`, with `mails`, `rows` and `total`). The hook looks only at mails created
in the order, or given `massmail:Recipient` in it, and at rows created in it, and it looks up only
their lines (a query for those lines), so a portion costs the same however many rows are prepared
already. Mails and rows are written by the module only, so no one else adds a line. The count is
taken over all mails and rows once, when the mailing is marked prepared (and at `skip` and
`unskip`); a list of more than 500 rows is marked prepared in a call of its own after the last
portion of rows (that portion answers `more: true` with all rows done), which counts them itself.

The last portion attaches [`massmail:Prepared`](types.md#massmailprepared) (`total`,
`skippedRows`, `errorRows`, `input`, `fingerprint`) and detaches `Preparing`. `input` is the
fingerprint of the inputs as the first portion took it (`Preparing.input`). The mailing is then
`checked`, or `checked_with_errors` when a row failed. `progress` lists the rows without a mail
(`rows`).

**An error of the list as a whole** is no failure of the work. The module keeps it at
`Preparing.listError` as `<error_id>: <description>`, without anything of the list's content, the
author gets the task `fix_list`, and the step answers `more: false` with `listError`. The mailing
is `prepare_failed`. These errors are:

| Code | When |
|---|---|
| `massmail.bad_list` | The list cannot be read in its format (the description names a line where it can), a column appears twice in the header, or the list is empty |
| `massmail.missing_columns` | A column the template or the column settings name is missing; the description names the columns |
| `massmail.no_rows` | The list has no recipient, or the mailing has no list |
| `massmail.list_too_large` | More than 5000 rows, or more than 16 MiB: split the list into several mailings |

The author mends it by taking another list in (`acceptList`), or by changing the mailing and
calling `prepare`.

**Any other error** (a broken template, no sender address, an asset that cannot be read, an
error of the kernel or of `mail`) fails the portion: the call answers the error and has written
nothing. The drone reports it, and the kernel counts the attempt, see [failures](#failures).

**Stopping a preparation.** The author detaches `massmail:Preparing` with an order of the kernel,
or calls `discard`. When mails were made already, the module attaches `massmail:Discarding` with
`then: "draft"` and the drone removes them.

**After a preparation that failed in the middle**, mails and rows of the first portions exist. `discard`
with `then: "prepare"` removes them and starts anew; `then: "draft"` leaves a draft. Until then
`acceptList` and `prepare` refuse (`massmail.has_deliveries`). A failed preparation without mails
takes a new list, or `prepare`, at once.

## Leaving rows out

While a mailing is prepared and not approved (`checked` or `checked_with_errors`), a writer of the
mailing decides about single rows:

- `skip {id, line, reason?}` leaves a row out: its mail is deleted and a `massmail:Row` with
  `skipped` (the reason, default `author`) takes its place *(system)*. A row that could not be built
  is marked `skipped` and no longer counts as an error, so skipping the faulty rows makes a
  `checked_with_errors` mailing `checked`.
- `unskip {id, line}` takes a left-out row in again, also one the skip column left out: the row is
  built from the list as it was taken in, its mail stored at `mail` (`mail:compose` as in the
  preparation, with a new `Message-ID` that carries the time in microseconds and the fingerprint
  before the call) and the `massmail:Row` deleted *(system)*. A row that
  cannot be built keeps its `massmail:Row` with `error` (and no `skipped`), and the answer names
  the error.

Both write `Prepared.skippedRows`, `errorRows` and a new `fingerprint` in the same order, so a
count, a fingerprint or an approval seen before no longer fits, and the task the new state wants
in that order as well. A row that is
already as asked answers `changed: false`. Refusals: `rights.denied` (no write on the mailing),
`massmail.changed` (the inputs changed since the preparation: prepare it anew),
`massmail.not_checked` (any other state, an approved mailing included), `massmail.no_line` (no row
of that line), `massmail.bad_params` (no `line`).

## Discarding

`discard {id, then}` removes the prepared mails of a mailing that is not approved: `then` is
`draft` (back to a draft, default), `prepare` (prepare anew) or `delete` (delete the mailing). It
also stops a running preparation. The caller must be able to write the mailing, and with
`then: "delete"` to delete it as well (`rights.denied` otherwise). An approved mailing is never
discarded (`massmail.approved`; stop it with `final` instead). A mailing already being discarded
answers as it is.

A writer of the mailing may also attach `massmail:Discarding` directly, with an order of the
kernel, giving `then` and nothing else; any other attribute is refused (`massmail.module_only`),
and so is `then: "delete"` when the writer may not delete the mailing.
The module then detaches `Preparing` at once and writes `since`, `phase`, `portion`, `runBase` and
`tx` itself (hook `syncTask`).

The drone calls `stepDiscard` until `more` is false. The steps go by `Discarding.phase`, each one
repeatable. They work every mailbox of the campaign: the one linked (a mailing whose mailbox was
unlinked has none) and every one an unfrozen mail of the campaign names (the mailbox may have
changed since the mails were stored). The first step keeps them at `Discarding.mailboxes`, since
the mails that name one are deleted on the way. With mails in more than 20 mailboxes, `discard`
refuses (`massmail.too_many_mailboxes`) before anything is written.

1. `cancel`: `mail:cancelCampaign` per mailbox until it answers `more: false`. Nothing of an
   unapproved mailing is queued, so this is one call per mailbox as a rule; after the first
   mailbox, no further call is started once the time of the step is spent (see below).
2. `release`: the module asks `mail` first (`mail:deleteCampaign` with `probe: true`, which
   writes nothing and never refuses for the state of the campaign), because a call that `mail`
   refuses fails the whole step. While `mail` counts cancelled mails of the campaign in the send
   window of the mailbox (`releasable`; only mails queued by older versions of `mail`),
   `mail:deleteCampaign` releases them, 50 per call. A call that releases the last of them goes on
   to delete the campaign, which `mail` refuses while other mails are open; so the module calls it
   only while more than 50 are left or no other mail is open, and deletes the other mails first.
3. `mails`: the mails of the mailing's campaign that are not frozen and not sent, whatever
   mailbox they name (also a mail stored without its row; while some are counted in the send
   window, only the others), and then its rows without a mail (`massmail:Row`) are deleted, at
   most 25 per call, one order each, and no further one once the time of the step is spent (at
   least one per call). Mails left in the window are released then, as in step 2, once no other mail of
   that mailbox is open; while one is (sent and not frozen yet), the step answers
   `massmail.campaign_open`, as in step 4.
4. `campaign`: per mailbox with a campaign, the probe must say `deletable`; while it does not (a
   mail of the campaign is still open: neither frozen nor withdrawn), the step answers
   `massmail.campaign_open` with `open`, `sent` and `failed`, and the drone tries again later.
   Then `mail:deleteCampaign` until it answers `more: false`. Without a campaign there is nothing
   to do.
5. Then `Prepared`, a `Preparing` that still hangs, and `Discarding` are detached, and `then` is
   done: `draft` leaves a draft, `prepare` attaches a new `Preparing` (when the mailing has a
   list), `delete` deletes the mailing; its lists (the one linked and older ones) and its
   progress object go with it, each unless something else live points to it (hook `onDeleted`).
   The campaign at `mail` went in step 4, so `then: "delete"` leaves nothing of the mailing
   behind but frozen records. A task the mailing still carries (the module's own when it was not
   yet taken off, or one without a role) is detached in the same order first; a task with the
   role of another module stays and the delete fails, see
   [deleting objects that carry a task](#deleting-objects-that-carry-a-task).

An error of `mail` in a step (`lock.held` or `version.changed` while the drone of `mail` holds the
mails, say) is passed on. The step then wrote nothing, and the drone tries again later from the
phase written.

**The time of a step.** The kernel ends a call after 10 seconds, the end of its order included,
and every write at `mail` runs `mail`'s hooks in the same order (about a second per mail on a busy
host). So the steps that write per mail (`stepHandOver`, `stepDiscard`, `stepCancel`) write one
order per mail and start no further one once 3 seconds have passed since the call started; each
call does at least one, and answers `more: true` while work is left.

**Discarding and approving cannot cross.** `discard`, and every step of discarding, write as the
carrier at the version of the mailing they read. An approval in between makes the write fail with
the kernel's `version.changed`. A step that finds the mailing approved only detaches `Discarding`
and touches neither mails nor campaign; it answers `more: false` with `phase: "approved"`.

A mailing with prepared mails is not deleted directly (`massmail.has_deliveries`); `discard` with
`then: "delete"` is the way.

### References protect what is deleted

With a kernel that protects referenced objects, nothing is deleted while a live reference from
outside points to it: a link from a document or a case file to one of the mails, a task of another
module about the mailing, or an open clone of the mailing (its link `clonedFrom` to its source
counts like any reference). References from frozen objects hold nothing, nor do references among
what is deleted together. The kernel refuses such a deletion at the end of the order
(`object.referenced`) and undoes the whole order.

So the module asks the kernel first, as its carrier: what would hold these objects if they were
deleted now (the kernel's host function `blockers`; it only reads and runs no hook). Ask first,
then delete: a reference made in between is still refused at the end of the order, and the
whole step is undone. A delete the kernel would refuse for another reason (a frozen object, say)
answers that error at the question already, and nothing is written. A reference made between
the question and the delete is refused by the kernel at the end of the order with its own error
`object.referenced`, which names the holders as the carrier sees them; for a step of the drone
that error may reach the failure kept at the mailing. An object that is gone
already (the kernel does not find it) is left out and not deleted again. A refusal the kernel
would give for something the carrier cannot read (`blockers.unavailable`) counts as references in
the way that are all hidden: `moreHidden: true`, nothing named.

- `discard` asks for a bounded sample of what it would delete: the first 100 mails of the
  campaign that are neither frozen nor sent, then (with room left) the rows without a mail, and
  with `then: "delete"` the mailing. So it answers in time however many mails the mailing has;
  the steps ask about every portion before they delete it (below), so a reference beyond the
  sample stops discarding there. `discard` with `probe: true` answers `more: true` when there is
  more than the sample. With
  `then: "draft"` and `"prepare"` the mailing stays, and references to it do not matter. With
  references in the way it writes nothing and answers `massmail.referenced` (409) with
  `blockers` (each `{object, type, field, target}`, at most 100; `transaction` when an open
  transaction holds one, and the first of those also as `transaction` beside `blockers`),
  `total` (the number named) and `moreHidden`, and `hiddenSettings: true` when one of the
  hidden ones is held by a person's own settings (only that person sees them: ask the people who
  use the object). It names
  only references whose holding object the caller may read; the others, and any beyond the 100
  named, make `moreHidden` true (an administrator of the tenant sees more of them, but not those
  held by a person's own settings). Whether anything is in the way is asked as the carrier; when
  something is, the question is asked again in the caller's identity, so that a holder the
  caller reads and the carrier does not (a person's task in a room of another module) is named
  too. A reference of a clone carries `clone: true`
  and `mayUnlink` (whether the caller may write the clone, on one of its types, which ending its
  link `clonedFrom` there needs). `discard`
  with `probe: true` gives the same list as an answer (`allowed: true` when nothing is in the
  way) and writes nothing.
- `stepDiscard` asks again: the first step for the same sample before it cancels anything, each step of
  `mails` for its portion, and with `then: "delete"` the step that deletes the campaign for the
  mailing first. With references in the way the step writes nothing and fails with
  `massmail.referenced` naming none of them (`blockers` empty, `total` 0, `moreHidden: true`):
  the error stays at the mailing (`massmail:DiscardingFailure`) for everyone who reads it, and
  the carrier sees more than they may. `discard` with `probe: true` names those the caller may
  read. The drone tries again
  later, from the phase written, until the kernel counts the work failed for good
  (`discard_failed`, see [failures](#failures)). The failure goes to the administrators; no task
  is written for it in this version.

Then the references are resolved (unlinked at the object that holds them, or that object
deleted), and `discard` or the step is tried again. The module never resolves a reference of
another module, nor the origin of a clone: that is unlinked at the clone, by whoever may write it.
It resolves its own: an approval that is not frozen loses its link to a mailing being deleted
(hook `onDeleted`; it stays as a record with `mailingId`).

The other deletes of the module do not ask first: `skip` deletes the mail of the row and
`unskip` the row without a mail, and a preparation deletes a mail of its campaign that was left
without its row; a live reference there refuses that operation (or fails that step of the
preparation) with the kernel's `object.referenced`, and nothing of it is written. The
upgrade from an older version asks before it deletes the rows and the mails of a draft: while a
live reference points to one of them the mailing waits (reason `referenced`), and the upgrade
goes on with the others.

A clone of a mailing starts as a draft and holds its source while it is open; see
[cloning](#cloning).

What the module itself refers to holds nothing extra: a row left out names its reason as text
(`skipped`), not as a reference, and a mail made by the module refers to the campaign only, not to
the mailing, its list or its assets. A closed mailing is frozen and holds nothing either.

## Approving

`approve {id, count, fingerprint}` is the confirmation of a person. `fingerprint` is
`Prepared.fingerprint` as `progress` and `preview` showed it, and it is required: it binds the
approval to exactly the mails shown (prepared mails without a fingerprint are
`massmail.not_approvable`) (the count alone stays the same when a row is left out and
another taken in). In this order it refuses:

| Refusal | When |
|---|---|
| `operation.human_only` | From the kernel, before the module runs: the operation is declared `humanOnly`, and the caller is an agent, a drone or module code |
| `massmail.human_required` | The module's own check: the caller is no account of a person (`base:PersonAccount`). Agents and drones never approve |
| `massmail.not_a_mailing`, `massmail.not_readable` | The caller cannot read the mailing, or its mailbox |
| `rights.denied` | The caller may not create a `massmail:Approval` beside the mailing (profile `approver`) |
| `massmail.render_failed_rows` | The mailing is `checked_with_errors`: leave the faulty rows out (`skip`) or take a corrected list in |
| `massmail.changed` | It changed since it was prepared: prepare it anew |
| `massmail.loading` | It is being prepared |
| `massmail.not_approvable` | Any other state but `checked` |
| `massmail.count_mismatch` | `count` is not the number of mails that go out (`total` less `skippedRows`); `params.expected` names it |
| `massmail.fingerprint_required` | `fingerprint` is missing or null |
| `massmail.fingerprint_mismatch` | `fingerprint` is not `Prepared.fingerprint` (the prepared mails changed since they were shown, for example by `skip` and `unskip`); `params.expected` names it |
| `massmail.four_eyes` | The mailing has `fourEyes` and the caller is its author (the account that created it) |

Then it creates the [`massmail:Approval`](types.md#massmailapproval) in the caller's identity, so
the right to create one is the right to approve: `mailingId`, `count`, `at` and `fingerprint`, the
fingerprint of the prepared mails as `Prepared.fingerprint` names it. In the same call the module
attaches `massmail:Approved` (linked to the approval) and `massmail:HandOver`, and freezes the
list *(system)*. The answer names the state `handing_over`. Nothing is sent yet.

A person who approves needs `massmail:approver` and read on the mailbox (`mail:mailboxUser`), no
right to send at `mail`: the module hands over as its carrier.

**What four eyes compares.** `fourEyes` compares the approver with one account only: the one that
created the mailing. An agent that worked for the approver, and people who changed the mailing
later, are not considered.

## Handing over

`stepHandOver` gives the mails their order to send, at most 50 mails per call, one order per mail,
and no further one once 3 seconds have passed since the call started (at least one per call; see
[the time of a step](#discarding)), going by id from where the last portion ended
(`HandOver.after`):

1. It checks that the approval still fits the preparation: the approval linked from `Approved`
   names the fingerprint `Prepared` holds. Otherwise `massmail.approval_mismatch` with
   `params.final: true`, and nothing is handed over.
2. Every mail of the portion that has no order yet gets `mail:SendOrder` *(system)*; rows left out
   or not built have no mail. A mail that carries a send log already, or is frozen, is skipped.
   The hook `checkRecipient` lets nobody else attach the order, and nobody before the approval.
3. It writes `HandOver.after`, `done` and the progress object; the last portion detaches
   `HandOver`. The mailing is then `sending`.

From then on sending belongs to `mail`: its queue, its retries, its send log.

The hand-over is not the only way to the order. An account that may create `mail:SendOrder` at
the mails (and whom `mail` lets place it) can order single mails of a mailing that is approved or
stopped (`sending`, `handing_over`, `stopped`) outside the hand-over; the hook `checkRecipient`
lets it through, because the mailing may send. Such a mail goes out as any other, but the
hand-over skips it and does not count it: the count of the hand-over (`handOver.done` and the
progress of the job `handover`) then lags behind the mails that got their order. The number
`handed` of the close is counted over the mails and includes them.

With `Stopping` and `final` the step hands nothing further over: it detaches `HandOver` and
answers `more: false` with `stopped: true`. A stop without `final` pauses the campaign at `mail`
and does not hold the hand-over back: mails still get their order and wait at `mail` until the
campaign is resumed.

## Stopping, resuming and ending

Stopping is the subtype `massmail:Stopping` at an approved mailing that is not closed.

- **Stop.** `stop {id}` attaches it in the caller's identity (`at`, `final: false`); the author
  and an approver may also attach it directly with an order of the kernel. The hook `onStopping`
  then pauses the campaign at `mail` *(system)* (`mail:pauseCampaign`): nothing more goes out. The
  mailing is `stopped`.
- **Resume.** `resume {id}` detaches it, or the person detaches it directly; the hook resumes the
  campaign (`mail:resumeCampaign`). Only a `stopped` mailing is resumed.
- **End.** `stop {id, final: true}` attaches it with `final`, or sets `final` at one that hangs.
  The mailing is `ending`, and an ending is not undone. The drone calls `stepCancel`: each call
  cancels one section of the campaign at `mail` (`mail:cancelCampaign`) and passes `cancelled` and
  `more` on. When `mail` answers `more: false`, the module deletes the mails that were prepared but
  never handed over (no order to send, no send log; a hand-over stopped half-way, or none at all),
  at most 25 per call and no further one once the time of the step is spent, so that the
  campaign can go at `mail` (`mail:deleteCampaign` refuses while one of them is open). A mail a
  live reference from outside holds is left (and keeps the campaign until that reference is
  resolved and the mail deleted at `mail`). `Stopping.unsent` counts the deleted ones and
  `Stopping.after` keeps the place; both are written by the module only. Then the module counts
  the mails and closes the mailing: `massmail:Closed` with `reason: "ended"` and the numbers
  (`mails` includes the deleted ones), `HandOver` and `Stopping` detached.

`stop` and `resume` at any other state answer `massmail.not_stoppable` with the state. A caller
without the right at `massmail:Stopping` gets `rights.denied`. `stop` at a mailing that is stopped
already, without `final`, answers the state and writes nothing.

A campaign cancelled or deleted at `mail` past the module ends the mailing the same way: the
[hourly check](#the-hourly-check-watch) notices it and sets `final` (or closes the mailing at
once when no mail still carries the order); a deleted campaign only once `mail` itself confirms
it gone. Cancelling at `mail` takes the orders back; the mails
themselves stay `draft` at `mail`, their send log says `withdrawn`.

A stop holds back only what has not gone out yet. Pausing and cancelling are the campaign
operations of `mail`; what they do with a mail that is being sent at that moment is described
there.

## The step contract

`stepPrepare`, `stepDiscard`, `stepHandOver` and `stepCancel` are made for the operations drone.
The drone finds work by a [filter](#filters), locks the object, and calls the step until `more`
is false.

**The caller** is the module's carrier, or an account that may write the work type at the
mailing: `massmail:Preparing` for `stepPrepare`, `massmail:Discarding` for `stepDiscard`,
`massmail:HandOver` for `stepHandOver`, `massmail:Stopping` for `stepCancel`. The profile
`preparer` carries the first two, `handover` the last two. The steps are the drone's work: the
profiles for persons carry no write on `massmail:Preparing`, `massmail:Discarding` or
`massmail:HandOver` (`author` may only detach `Preparing` and attach `Discarding`), so an author
or approver calls none of `stepPrepare`, `stepDiscard` and `stepHandOver`; only their right at
`massmail:Stopping` passes the check of `stepCancel`. The step itself reads
and writes as the carrier, so the drone needs no right at the mailing, its list or the mails.
Anyone else gets `massmail.not_preparing` (`stepPrepare`) or `massmail.not_a_mailing` (the
others), as for an object that is no mailing.

**The call** is `{id, tx?, portion?}`. `portion` numbers the portions of one run of the drone from
1; the first call of a run may leave it out. `tx` is passed back as the module answered it.

**The answer:**

| Field | Meaning |
|---|---|
| `more` | `true` while work is left; `false` also when there is nothing to do (the work type is gone, or the state is another; `stepPrepare` then names `state`) |
| `tx` | Always `""`: the module opens no transaction over several calls |
| `portion` | The number, within the drone's run, of the portion this call applied; 1 for a call that starts a run |
| `progress` | `{done, total}` (`stepPrepare`, `stepHandOver`) |
| `repeated` | `true` when the call repeated a portion that is written already; nothing was done |
| `phase`, `then` | `stepDiscard`: the step reached, and with `phase: "done"` what followed |
| `listError` | `stepPrepare`: the error of the list as a whole, with `more: false` |
| `stopped` | `stepHandOver`: the mailing is ending, nothing further was handed over |
| `cancelled` | `stepCancel`: the mails `mail` cancelled in this section |
| `unsent` | `stepCancel`: the mails never handed over deleted so far, once deleting started |

**Counting portions.** The module keeps two numbers at the work type: `portion`, the portions it
wrote in all, and `runBase`, that number when the current run of the drone started. A call without
`portion`, or with `portion` 1, starts a run: `runBase` becomes `portion`. A call with `portion` p
of 2 or more is a repetition when `runBase + p` is not above `portion`: its answer was lost, the
portion is written, and the module answers `repeated: true` with `more: true` and does nothing.
Starting a run twice is harmless, because every call goes on from the position written.
`stepCancel` takes no `portion` and counts none: its section is one call of `mail:cancelCampaign`,
which is repeatable, and a portion of deleting moves its place (`Stopping.after`) with the mails it
deleted.

**One portion is one order of the kernel.** Within it the module writes one order per mail and
then the work type. The kernel checks an expected version only for an object an order locks, so
the first of them holds the mailing (`hold`, which writes nothing) at the version the step read,
and the closing order names that version again (except after deleting rows, which are parts of
the mailing and give it a new version; the hold binds it then). A write of the mailing committed
in between (a stop, an approval) refuses the step with `version.changed`, and nothing of it is
written. It is written completely or not at all. A portion that lost a race with another write fails with a passing
conflict of the kernel (`version.changed`, `order.retry`, `lock.held`) and is repeated. Repeating
a call never makes a mail twice.

**By hand.** An account that holds the drone's profile for a step may call it by hand in a loop
until `more` is false, without `tx` and `portion`; every answer then names `portion: 1`.

### Failures

Failed work is counted by the kernel, not by the module. `massmail:Preparing`, `Discarding`,
`HandOver` and `Stopping` are processing types with three attempts (`@retries(3)`, failure
context `massmail`).

1. A step that fails answers an error and has written nothing.
2. The drone calls `failPrepare` (preparation) or `failStep` (the other steps) while it still
   holds its lock: `{id, tx?, kind, error}` with `kind` `retry` or `failed`. The module has
   nothing to roll back, counts nothing and writes no task; it answers `{rolledBack: false}`. Any
   other `kind` is `massmail.bad_params`.
3. The drone reports the attempt to the kernel (`POST /v1/objects/{id}/fail` with the processing
   type). The kernel counts it and sets a waiting time; a lock by the filter leaves the object out
   meanwhile.
4. With the third attempt, or with a final failure, the kernel attaches the failure type
   (`massmail:PreparingFailure`, `DiscardingFailure`, `HandOverFailure`, `StoppingFailure`) and
   lists the object for the administrators. The mailing then shows `prepare_failed`,
   `discard_failed` or `handover_failed`. Such a failure gives no task: it is the administrators'
   to look at, as the kernel's documentation describes.

A step that fails **for good** answers an error with `params.final: true` (today:
`massmail.approval_mismatch`); the drone reports it to the kernel as final. Module code cannot yet
report a failure to the kernel itself, see [known limits](#known-limits-of-this-version).

## Progress

`progress {id}` reads the mailing in the caller's identity and answers:

| Field | Content |
|---|---|
| `mailing`, `state`, `frozen`, `open` | The id, [the state](#the-state-of-a-mailing), whether the mailing is frozen, and `open: false` once it is closed. A mailing of an older version the upgrade left waiting answers only `{mailing, state: "upgrade_pending", upgradeWaiting: {reason, at}}` ([the upgrade](#the-upgrade-from-030)) |
| `list` | The id of the recipient list |
| `preparing` | `{since, done, total, listError}` while `massmail:Preparing` hangs |
| `prepared` | `{at, total, skippedRows, errorRows, fingerprint}`: the number to approve is `total` less `skippedRows` |
| `discarding` | `{then, since, phase}` |
| `approved` | `{at}` |
| `handOver` | `{since, done}` |
| `stopping` | `{at, final}` |
| `closed` | `{at, reason, mails, handed, sent, failed, cancelled, skippedRows, errorRows, closedAt, closedBy}` (the last two once the author confirmed the closing) |
| `progress` | The last work, from the object `massmail:Progress`: `{mailingId, job, done, total, at}`, `job` being `prepare`, `discard` or `handover` |
| `rows` | The rows that became no mail, as the caller reads them: `[{line, skipped?, error?}]`, the first 100 by line; `rowsMore` tells there are more |
| `task` | The task at the mailing: `{kind, role, status, subject, assignees}` |

A field whose subtype does not hang is `null`. For a prepared mailing not yet approved,
`progress` computes the fingerprint of the inputs, so `changed` shows here even before a hook or
the hourly check has changed the task.

While a mailing is sending, the numbers of sent and failed mails are at `mail` (the mails with
`campaign` the id of the mailing, and their send log). The module counts them once, when it closes
the mailing.

## Tasks

While a person has to decide or act, the module attaches a task of the module `tasks`
(`tasks:Task`) to the mailing, and detaches it once nothing is left to do. A mailing carries at
most one task.

| State | Task kind | `role` | Assigned to |
|---|---|---|---|
| `prepare_failed` with an error of the list | `fix_list` | `massmail:author` | the author |
| `checked_with_errors` | `fix_rows` | `massmail:author` | the author |
| `changed` | `prepare_again` | `massmail:author` | the author |
| `checked` | `approve` | `massmail:approver` | nobody: everyone holding the role sees it |
| `closed` | `closed` | `massmail:author` | the author |
| any other | none | | |

The author is the account that created the mailing. A preparation that failed for another cause
than its list, and a failed hand-over or discarding, get no task: the kernel lists them for the
administrators. A mailing closed by the upgrade from an older version gets none either, nor does
a closed mailing whose closing was confirmed (`confirmClose`).

For the task, a prepared mailing whose inputs cannot be read any more counts as `changed`, but
only when an input is gone: the object is not found, not readable, has no content, or has too many
parts, or the mailbox is unlinked (no sender). `progress` follows the same rule. Any other error of
reading is passed on.

The task carries `status: "open"`, the `role`, `origin: "massmail"` and a `subject` of the form
`<kind> · <detail>`: `fix_list · massmail.missing_columns`, `fix_rows · 3/2000` (rows with errors
of all rows), `prepare_again`, `approve · 1997` (the number of mails that go out),
`approve · 1997 · four-eyes` (the author may not approve), `closed · sent` or `closed · ended`. It
names nothing of the mailing's content: no name, no mail subject, no address, no value of the
list. People who may read tasks but not the mailing see it too.

**Who writes.** The object hook `syncTask` (phase `after`, as the carrier) brings the task in step
whenever a type is attached to or detached from a mailing, its attributes change, or its mailbox,
letterhead or list is linked or unlinked. Operations whose write runs no hook of the mailing bring
it in step themselves, and the [hourly check](#the-hourly-check-watch) repairs what changed
without any write on the mailing. When the kind changes, the task stays and its `role`, `subject`
and `assignees` are written; a closed task of another kind is opened again. A task with another
role is someone else's: it is left alone, and none of the module's is attached beside it.

**Who checks.** The transaction hook `checkTask` refuses every order that leaves a mailing with a
task of the module that does not fit its state, or without the task its state wants
(`massmail.task_mismatch`). `checked` and `changed` count as one there, because a foreign object
(the letterhead) can change a mailing without an order on it. Frozen mailings are not checked.

**The closing task.** A closed mailing keeps its task `closed` until its author confirms it with
`confirmClose {id}`. Nothing else ends it: the module `tasks` never lets a task with a role be set
`done` or `cancelled` (`tasks.status_reserved`). The caller of `confirmClose` is one of the task's
`assignees`, or whoever may write the mailing; anyone else gets `rights.denied`. A mailing that is
not closed answers `massmail.not_closed`. The module unlinks the ends of the task (`assignees`,
`escalateTo`, `concerns`, `editor`, `parent`, `series`, `current`; every end, also one whose
links the carrier cannot read),
detaches it, and writes `Closed.closedAt` and
`Closed.closedBy` (the caller's account). It answers `{mailing, closedAt, closedBy}`; a repeated
call answers the same values and writes nothing. A confirmed mailing wants no task any more, and
the next hourly check freezes it.

The task is a notice, never a condition: no operation asks whether a task hangs.

**Deleting objects that carry a task.** The module `tasks` hangs the marker `tasks:Open` (and,
once escalated, `tasks:Escalation`) at every object with an open task, and the kernel asks
`delete` on every type of an object it deletes, the marker included. The carrier holds no rights
on these types. So whenever the module deletes, as the carrier, an object in its room that
carries a `tasks:Task` (its own, or one without a role, such as a person's), it unlinks every end
of the task (each unlink names its reference, `tasks:Task.<end>`) and detaches it in the same
order, before the `delete`; `tasks` then takes the marker and the record off itself. This holds
for a mailing deleted by `discard` with `then: "delete"`, for the list and the progress object
that go with a deleted mailing, for a list replaced by a new one, for a `massmail:Row` deleted by
`discard` or `unskip`, and for the rows of an older version deleted by the upgrade.

Limits:

- A task with the role of another module (`<ns>:<name>`) is that module's: only its carrier may
  detach it (`tasks.part_reserved`), so the module leaves it, and the delete fails with
  `rights.denied`. A discarding step that would delete such an object fails and is tried again
  until that module has taken its task off.
- `tasks` takes only `tasks:Open` and `tasks:Escalation` off with the task. A task with a
  deadline (`tasks:Deadline`) leaves it behind, and the carrier holds no rights on it: a mailing,
  list or row with such a task is not deleted either (`rights.denied` on `tasks:Deadline`).
- Mails at `mail` lie in the rooms of their mailboxes, where the carrier writes no tasks; they are
  deleted as they are. An unsent mail that carries an open task (from another module, say)
  cannot be deleted by `discard` or `unskip`: the step or the call fails with `rights.denied`
  until the task is gone.

An account that deletes a mailing itself (with an order `delete`) needs `delete` on the marker
too while the mailing carries an open task; the module's profiles give no rights on it, and only
the module's carrier detaches the module's task (anyone else gets `tasks.part_reserved`). A
mailing that carries the module's task is deleted through `discard` with `then: "delete"`.

### The hourly check (`watch`)

The module declares one schedule, `watch`, every hour, as the carrier. It does what no hook sees
happen:

- An approved mailing whose hand-over is done, that is not stopped, and none of whose mails still
  carries the order to send, is closed: `massmail:Closed` with the numbers counted over its mails
  and rows without a mail (`mails`, `handed`, `sent`, `failed`, `cancelled`, `skippedRows`,
  `errorRows`).
- An approved mailing, sending or stopped, whose campaign was cancelled or deleted at `mail`
  without the module (by an account that may write the campaigns there, `mail:CampaignWrite`)
  ends as if it had been stopped with `final`, and nothing more is sent. While mails of it still
  carry the order to send, `massmail:Stopping` is attached with `final` (or gets `final`); the
  mailing is `ending`, and the operations drone withdraws the rest with `stepCancel` and closes it
  with `reason: "ended"`. Without such mails it is closed at once with the numbers.
- The reason of a close by the hourly check follows from the mails alone, the same rule in every
  case: `ended` when a mail of the mailing was withdrawn (or a hand-over stopped half-way left
  mails without the order), else `sent`. A campaign cancelled after all mails had gone out closes
  the mailing as `sent`.
- A cancelled campaign is seen in the carrier's read of the campaign. A campaign the carrier does
  not find is never taken as deleted on that read alone: it may lie in a room the carrier's rights
  do not reach (a private mailbox's room, say). The module then asks `mail` itself, with
  `mail:deleteCampaign` and `probe: true`, which only looks and reads the campaign as `mail`; only
  the answer `campaign: null` ends the mailing. `mail` checks its own rights for the call; from
  `mail` 0.16.1 on it reports missing rights as data (`allowed: false` with the error id as
  `reason`) instead of failing the call, and the module then leaves the mailing as it is. The
  module itself only checks that the call is well formed (the mailing names a mailbox, and both
  ids are printable ASCII without quotes or backslashes, at most 200 characters); the mailing is
  not asked about otherwise. Whenever `mail` does not confirm the campaign gone (it still finds
  it, it answers `allowed: false`, or its answer is no probe), the mailing stays as it is and is
  counted in `unconfirmed`. An answer without `allowed` (from an older `mail`) is taken as it
  comes: `campaign: null` ends the mailing. With a `mail` older than 0.16.1 a probe the carrier
  has no rights for fails, and with it the whole run, as every failing call does. A read of the
  campaign that fails decides nothing either. Two cases need no campaign and are not asked: a
  mailing with no mail at `mail` (all rows left out) never had one, and a sending mailing none of
  whose mails carries the order closes by its mails alone.
- A closed mailing gets its closing task; once its author confirmed it (`confirmClose`), the
  mailing is frozen.
- A prepared mailing that is not approved, and one with an error of its list, get the task that
  fits their state now.

Each mailing is read afresh and written in an order of its own, at the version read. A run lists
only the mailings that are not frozen (`_frozen = false`), page by page, and works them oldest
first, by the time of the subtype it found them by. It writes at most 200 mailings (fewer with the
parameter `max`) and reads on only while 6 seconds have not passed since it started; the others
wait for the next run. Only mailings whose listed form shows work are visited: one that is
sending or stopped (its campaign is read at `mail`, one query), a closed one that is confirmed or whose task is not in step, a checked one (the
fingerprint of its inputs is read on the visit), and any other not approved whose task is not in
step. A refused freeze would abort the whole run, so before it freezes a confirmed mailing the
module asks the kernel whether the carrier may freeze the whole object (`may` with `freeze`).
The kernel answers with the rights and the never-frozen types as the freeze checks them (not an
office session or a lock held at that moment, which a mailing does not have): nothing that is never frozen on the mailing or
one of its parts (a failure of the kernel, open work of another module), no block, and `freeze`
on every type the mailing carries itself, also one the carrier cannot read (not on the types a
type requires, nor on its parts). The profile `keeper` gives `freeze` on `massmail:Mailing`,
`massmail:RecipientList`, `massmail:Prepared`, `massmail:Approved` and `massmail:Closed`. A
mailing the kernel says no for is skipped and counted in `unfreezable`, the others go on, and it
is asked again in the next run; a type of another module left on it (a closed task, say) keeps
it unfrozen until that type is gone. A call
that fails aborts the whole order, so `mail` is asked about a campaign only after the other work
of a run, only in a run that wrote nothing else and before its 6 seconds are up, with at most
three calls per run (every call counts, one answered with `allowed: false` too), and no more once a
mailing was ended on its answer; the others are asked in a later run. The mailings to confirm are
taken oldest first, but the list starts at another place every hour (three places on, counted
round), so mailings that are never confirmed (their campaign lies where only `mail` sees it) do
not keep the others from being asked: with a run every hour, each of `n` such mailings is among
the first asked within `ceil(n / 3)` runs. **Limit:** a run that writes anything else (a close,
a freeze, a task) asks nothing, so an installation whose hourly check writes in every run never
confirms a missing campaign; its mailings stay `sending` or `stopped` and are counted in
`unconfirmed` until a quiet run comes, or someone stops them with `final`. More
than 20000 open mailings of one kind are an error (`massmail.too_many_open`): close or delete old
mailings. The answer is `{visited, closed, frozen, tasks, ended, left, unfreezable,
unconfirmed}`: mailings looked at, closed, frozen, with a task brought in step, ended (set ending,
or closed with `reason: "ended"` and then counted in `closed` too), left for the next run,
confirmed but not to be frozen, and those whose campaign the carrier did not find while `mail`
did not confirm it gone in this run. The mailings of an older version the upgrade left waiting have a schedule of their own,
`watchUpgrade` (see [the upgrade](#the-upgrade-from-030)). So a mailing is closed up to an hour after `mail` sent its last
mail, or later when many mailings are open.

## Hooks

Hooks marked *before* only read and may refuse; hooks marked *after* write as the carrier;
transaction hooks read at the end of an order and may refuse it as a whole.

The kernel runs the hooks of an object so: an update or delete runs the hooks of every type the
object carries, not only of the types the operation writes (`op.types` names those); attaching a
type runs the `attach` hooks of every type of the object (`typeName` the type attached), then the
`create` hooks of the type attached (`op.op` is `attach`); detaching likewise the `detach` hooks
of every type, then the `delete` hooks of the type detached (`op.op` is `detach`); a link or
unlink runs the hooks at both ends. Parts deleted with their whole run no hooks. The hooks below
are written for this: a hook on a type lets an update pass that does not write that type.

| Hook | On | What it does |
|---|---|---|
| `checkMailing` | *before* create, update, delete of `massmail:Mailing`, and link and unlink of `mailbox`, `letterhead`, `list` | Template, mailbox, letterhead and list change only in a state that allows it (`massmail.loading`, `massmail.mailing_fixed`). The values `replyTo`, `fromName` and `maxMailSizeKb` are checked as in `createMailing`. The deprecated attributes of older versions are the module's (`massmail.module_only`). `fourEyes` cannot be switched off (`massmail.four_eyes`). A mailing with prepared mails is not deleted (`massmail.has_deliveries`), an approved one never (`massmail.mailing_fixed`) |
| `checkModuleOnly` | *before* create, update, delete of `massmail:Preparing`, `Prepared`, `Discarding`, `Approved`, `HandOver`, `Stopping`, `Closed`, `massmail:Row` and `massmail:Progress` | These are attached, changed and detached by the module only (`massmail.module_only`), with these exceptions: a writer of the mailing may detach `Preparing` (while it is prepared or after a failed preparation) and attach `Discarding` (with `then` and nothing else) at a mailing that is not approved; `Stopping` is attached (with `at` and `final` only) at an approved mailing that is not closed, set `final`, and detached while not `final`, by whoever holds the right. An update of the mailing that does not write the hooked type passes (a writer changing the template of a prepared mailing, `final` at `Stopping` beside `Approved`). Deleting the whole mailing passes here; `checkMailing` decides |
| `checkRecipient` | *before* create, update, delete of `massmail:Recipient`, and attach of a type at a mail carrying it | `massmail:Recipient` is the module's: only the carrier creates, attaches, writes or detaches it, or deletes a mail carrying it. An update of the mail that does not write `massmail:Recipient` passes: `mail` sends, cancels and releases the mails of a campaign as its own carrier, and guards them itself (`mail:CampaignWrite`). Detaching another type runs no hook of the module; detaching `massmail:Recipient` runs its *delete* hook and is the carrier's. `mail:SendOrder` is attached to a mail of a mailing only while the mailing may send: it is approved, not closed and not ending (a stopped mailing counts), or it is a mailing of 0.3.0 or earlier with `status` `approved` that is not closed. Who attaches it does not matter: `mail` writes the order as its own carrier, also when the module hands the mails over, and checks itself who may trigger it (`mail:placeSendOrder`, `mail:sendRendered`). The mails 0.3.0 and earlier queued carry no `massmail:Recipient`, so this hook does not run when `mail`'s upgrade gives them their order; a mail that carries it at a mailing of 0.3.0 still passes while that mailing keeps `status` `approved`, before and after `upgradeStock`. `mail` asks a mailing without `status` nothing about its approval, so this hook is what keeps the mails of a mailing that is not approved from going out. `mail:DepositOrder` never: the mails of a mailing stay out of the archive (`massmail.module_only`) |
| `checkApproval` | *before* update and delete of `massmail:Approval`; transaction, on create | Only the module changes or deletes an approval (`massmail.module_only`). A new approval stands only together with the `massmail:Approved` of its mailing that links to it (`massmail.approval_mismatch`): an approval made by hand is refused |
| `syncTask` | *after* update, attach, detach at `massmail:Mailing`, and link and unlink of `mailbox`, `letterhead`, `list` | Brings the [task](#tasks) in step. When a writer detaches `Preparing` from a mailing with mails already made, it attaches `Discarding` with `then: "draft"`. When a writer attaches `Discarding`, it detaches `Preparing` and writes the module's attributes of `Discarding`. When a writer links a list to a draft directly, it attaches `Preparing`, as `acceptList` does |
| `onStopping` | *after* create and delete of `massmail:Stopping` | Attaching pauses the campaign at `mail`, detaching by a person resumes it; nothing at a closed mailing |
| `onDeleted` | *after* delete of `massmail:Mailing` | The list and the progress object of the mailing are deleted with it (not a frozen list) |
| `onAssetCloned` | *after* create of `massmail:Asset` with `clonedFrom` | The cloned asset gets as `ownerId` the mailing or letterhead it hangs at (a clone does not take `ownerId` over) |
| `checkTask` | transaction, `massmail:Mailing` | The task fits the state (`massmail.task_mismatch`) |
| `checkDeliveries` | transaction, `massmail:Recipient` created or attached, `massmail:Row` created | No line of a mailing's list is recorded twice, as a mail or as a row without a mail (`massmail.duplicate_line`), and a prepared, not yet approved mailing has as many mails and rows together as `Prepared.total` (`massmail.mails_mismatch`). Only mails created in the order, or with `massmail:Recipient` attached in it, and rows created in it are looked at, and only their lines are looked up: a mail that got its order to send or its send log is not. The count is taken at a prepared mailing only |
| `upgradeStock` | lifecycle `upgrade` | Brings mailings of older versions into this form, see [the upgrade](#the-upgrade-from-030) |

## Filters

| Filter | Type | Selects |
|---|---|---|
| `readyToPrepare` | `massmail:Preparing` | Preparations without an error of their list: `stepPrepare` |
| `readyToDiscard` | `massmail:Discarding` | Mailings whose prepared mails are to be removed: `stepDiscard` |
| `readyToHandOver` | `massmail:HandOver` | Approved mailings whose mails wait for their order: `stepHandOver` |
| `readyToCancel` | `massmail:Stopping` | Stops with `final`: `stepCancel` |
| `ownTasks` | `tasks:Task` | Tasks with a role of this module (`massmail:approver`, `massmail:author`) |
| `freezable` | `massmail:Closed` | Confirmed closed mailings that no failure or open work keeps from freezing (`watch` asks the kernel per mailing instead) |

The first four are the work of the operations drone, one per kind of work. When the drone locks
from them, the kernel leaves out objects that wait for a retry or failed for good.

## Cloning

The kernel clones objects (`{"op": "clone"}`, kernel 0.13.0-beta.1). A clone of a mailing is a
draft: it has the template and the settings, the mailbox, the letterhead and the assets of its
source, and its link `clonedFrom` to the source; it has no list, no state (no subtype of the
state, so no approval and nothing prepared), no rows and none of the attributes of version 0.3.0
and earlier. Take a list in for it (`acceptList`) to prepare it. Lists, the progress object,
approvals and mails carrying `massmail:Recipient` cannot be cloned: such a mail is refused when it
is cloned itself (`object.no_clone`) and left out when it is a part of another object's clone, so
a prepared mail never becomes a mail outside the approval of its mailing.

The assets cloned along belong to the clone: a clone does not take `ownerId` over, and the hook
`onAssetCloned` sets it to the mailing or letterhead the cloned asset hangs at; the same holds for
the assets of a cloned letterhead, and an asset cloned alone stays with its whole. So the clone
prepares with its attachments and images, and the source neither counts the copies nor changes its
fingerprint. The module counts an asset only when `ownerId` names the mailing or letterhead and
the asset hangs at it.

A mailing that carries content is not cloned (`massmail.module_only`): a clone would carry the
content along. A mailing of version 0.3.0 and earlier keeps its list as its content, also after
the upgrade made it a draft with a `massmail:RecipientList` (the kernel removes no content, and a
replaced content stays in the object's history), and content uploaded to a mailing counts the
same; create a new mailing and take its list in. A source the module cannot read is refused as
well.

Clone a mailing into its own room, the module's room `massmail` (with `room` or `sameRoomsAs` of
the source):

```json
{"op": "clone", "id": "<mailing id>", "ref": "copy", "sameRoomsAs": "<mailing id>"}
```

A clone into another room is refused: by the kernel (`rights.denied`, the module's profiles give
rights in the room `massmail`), or, once the mailing has assets, with `object.not_found` from the
module's carrier, which sets the owner of the cloned assets only in that room.

The hooks guard this as well: the create hook of the mailing, which gets `clonedFrom`, refuses a
clone that carries a type of the state (`massmail:Preparing`, `Prepared`, `Discarding`,
`Approved`, `HandOver`, `Stopping`, `Closed`) or an attribute of an older version (`status` and
the others listed at the mailing; also when they come as values given with the clone), and the
hook of `massmail:Recipient` refuses any clone that carries it; both with `massmail.module_only`,
also for the module's carrier.

A mailing that carries the module's task (`checked`, `prepare_failed`, `closed` and the other
states with something to do) is cloned without it: `tasks` marks `tasks:Task` `@noClone` from
version 0.8.0-alpha.4 on, so the clone, a draft, has no task, and the module attaches one when the
clone needs it (when it is checked, say). With an older `tasks` the kernel takes the task along
and the clone is refused (`rights.denied` for the task's type, or `tasks.role_reserved`); clone
only drafts without a task there, or update `tasks`.

An open clone keeps its source: deleting the source waits until the clone's `clonedFrom` is
unlinked at the clone ([references](#references-protect-what-is-deleted)).

## Errors

Every error is JSON with `error_id`, `description`, `params`, a `hint` that names the next step,
and `status`.

| HTTP | Codes |
|---|---|
| 400 | `massmail.bad_params` (a parameter is missing or wrong; `params.param` names it), `massmail.fingerprint_required` (`approve` without the fingerprint of the prepared mails), `massmail.unknown_operation` (no operation of that name; also `renderBatch`, `sendBatch`, `cancel` and `acknowledge`, which are gone) |
| 404 | `massmail.not_a_mailing` (also: a step by a caller without the right at the work type), `massmail.not_readable` (the mailbox or the letterhead cannot be read by the caller), `massmail.no_line`, `rights.denied` (the module's own, see below) |
| 409 | `massmail.not_draft`, `massmail.loading`, `massmail.mailing_fixed`, `massmail.module_only`, `massmail.not_preparing`, `massmail.approved` (`discard` at an approved mailing), `massmail.has_deliveries` (deleting a mailing with prepared mails), `massmail.changed`, `massmail.render_failed_rows`, `massmail.not_approvable`, `massmail.count_mismatch`, `massmail.four_eyes`, `massmail.human_required`, `massmail.approval_mismatch`, `massmail.not_stoppable`, `massmail.task_mismatch`, `massmail.duplicate_line`, `massmail.mails_mismatch` (a prepared mailing has another number of mails and rows without a mail than its list has rows), `massmail.key_taken` (`mail` holds a mail of the row's key that is not this row's to take over), `massmail.fingerprint_mismatch` (`approve` with another fingerprint than the prepared mails have), `massmail.not_checked` (`skip` or `unskip` at a mailing that is not checked), `massmail.too_many_open` (`watch`: more than 20000 open mailings of one kind; `watchUpgrade`: more than 20000 waiting mailings of an older version; `discard`: more open mails or rows of the mailing than twice the longest list, or more than 10000 open approvals of it), `massmail.too_many_mailboxes` (`discard`: the mails of the campaign name more than 20 mailboxes), `massmail.not_closed` (`confirmClose` at a mailing that is not closed), `massmail.campaign_open` (`stepDiscard`: a mail of the campaign is still open at `mail`; tried again later), `massmail.referenced` (`discard`, `stepDiscard`: live references from outside point to what would be deleted), `massmail.upgrade_pending` |
| 422 | `massmail.bad_template`, `massmail.no_sender`, `massmail.too_many_parts` (more than 500 assets, or more than 8 MiB of assets), `massmail.bad_answer` (`mail:compose` named no mail); as an error of `preview` and otherwise recorded at the row (`Recipient.error`): `massmail.render_failed`, `massmail.bad_address`, `massmail.no_recipient`, `massmail.too_large`; as an error of `preview` and otherwise recorded at the preparation (`Preparing.listError`): `massmail.bad_list`, `massmail.missing_columns`, `massmail.no_rows`, `massmail.list_too_large` |

The kernel passes on only these four statuses from module code; every error of the module has
one of them. `massmail.not_approved` is declared with status 409 and not raised.

Where an operation itself finds that the caller lacks a right (`acceptList`, `prepare`,
`discard`, `approve`, `stop`, `confirmClose`), it answers `rights.denied` with status 404, as the
kernel does, and a hint; a right the kernel refuses is the kernel's own `rights.denied`. Errors of
the kernel and of `mail` are passed on unchanged, among them `operation.human_only` (`approve` by
an agent, a drone or module code), `module.timeout` (the call ran too long and wrote nothing),
`module.upgrade_pending` (the upgrade is still running), the passing conflicts `version.changed`,
`order.retry` and `lock.held`, and whatever `mail:compose` and the campaign operations refuse
(`mail.header_mismatch`, `mail.campaign_in_use`, …). A failed call of another module aborts the
whole order, so a step in which `mail` refuses wrote nothing.

## The upgrade from 0.3.0

The lifecycle hook `upgradeStock` runs once per tenant when the module is updated, as the carrier,
in sections of up to 25 mailings and 6 seconds each (the rest of a page follows in the next
section), walked by a cursor in its `state`; the kernel calls again while it answers
`more: true`, and the module's operations answer `module.upgrade_pending` meanwhile.
**The hook makes no call of `mail`**, so `mail` can never hold the upgrade up: it reads and writes
objects only, and every section can run twice. Its answer names the mailings it left waiting in
`state.waiting` (`{id, reason}`, the first 100) and counts them in `state.waitingCount`.

1. **Nothing may be on its way.** An approved mailing of the older version whose rows are not all
   handed over refuses the upgrade before anything is written (`massmail.upgrade_pending`, with
   the id): let it finish, or cancel it, with the older version first, then update again.
2. **Finished mailings** (approved and handed over, or cancelled): the generator is removed, the
   mailing gets `massmail:Closed` (`reason` `sent` or `ended`, the numbers it kept,
   `migrated: true`) and is frozen. Its rows (`massmail:Delivery`) and its old attributes stay as
   records, all but `status` and `dispatcher`, which are emptied (the older version named the
   approving person as `dispatcher`, whom `mail` would let queue mails under the campaign again).
   It gets no closing task.
3. **Drafts**: the rows are deleted (200 per call), the list kept as the mailing's content becomes
   a `massmail:RecipientList` the mailing links to, the attributes of the older version are
   emptied (`status` too), a task or preparation of the older version is detached, and a mailing with a list gets
   `massmail:Preparing`: the operations drone prepares it anew.

`mail` asks a mailing that has a `status` for its approval when it sends (only `approved`
passes; a mail of another holds back), one without leaves that to the module, which checks it when
it hands the mails over. So emptying `status` must never release a mail held back. The hook
brings a mailing over only where nothing at `mail` needs a call: an approved mailing none of whose
unfrozen mails can still go out (it reads at most 200 of them; with more, `counting`), a cancelled one without an unfrozen mail, a draft without any
mail. Every other keeps its `status`, gets a reason at `upgradeWaiting` (`pending`, or what its
mails show: `queued:<mail>`, `no_mailbox:<mail>`, `counting`; `referenced` for a draft whose rows
a live reference from outside points to, `error:<error id>` for one whose rows the kernel would
not delete for another reason, a frozen row say: nothing of it is deleted then) and the time at
`upgradeWaitingAt`, and is left to the schedule `watchUpgrade`. A later upgrade leaves a mailing
that waits as it is.

`watchUpgrade` runs every five minutes and tries one waiting mailing per run (of those with
`upgradeWaiting`), in turn by the time.
It makes the calls the hook leaves out:

- a mailing whose `status` is not `approved` has its campaign cancelled at `mail`
  (`mail:cancelCampaign`, until `more: false`, per mailbox it linked or its mails name) where a
  campaign exists or an unfrozen mail of it names the mailbox (`mail` creates a cancelled
  campaign then, which stops any later sending of those mails);
- of a draft, the mails of the campaign that never went out and that nothing holds (a draft or a
  failed one without the order to send) are deleted, at most 200 per try (none while a live
  reference from outside points to one of them: reason `referenced`); those of a finished
  mailing stay as records at `mail`;
- the unfrozen mails of its campaign are read, all of them and whatever mailbox they name, or
  none (at most 2000 per try; with more the mailing waits, reason `counting`): while one may still
  go out (it has the order to send, or it is queued in the way of an older version and neither
  cancelled, withdrawn, sent nor failed), the mailing waits (`queued:<mail>`, or
  `no_mailbox:<mail>` for one that names no mailbox);
- then the campaign of a mailing that is not approved is deleted where the probe says
  `deletable` (`mail:deleteCampaign`). A draft needs it gone, so that it is prepared with a new
  one: a mail sent but not frozen yet keeps it until `mail` freezes it, and the draft waits for
  that (`campaign:<mailbox>`). The cancelled campaign of a finished mailing may stay.

Every try writes the reason and the time anew, also while it makes progress (`rows`, `unsent`,
`cancelling`). An error of the module's own (an answer of `mail` it cannot use) is kept as the
reason `error:<error id>`, and so is a probe `mail` answers with `allowed` other than `true`
(`error:<reason>`, `error:rights.denied` without one). What the try did before is kept: a
campaign already cancelled (or, of a draft, already deleted) in another mailbox stays so, which is
what the upgrade does to such a mailing anyway, and the next try goes on from there. Nothing
further is deleted, and a mailing that is not brought over keeps its `status`. A call of `mail` that fails cannot be caught in the kernel: it discards
that run, nothing of it is written, and the next run takes the next mailing, so one mailing whose
calls keep failing keeps none of the others waiting.

The carrier makes these calls without being the campaign's `dispatcher` (the older version named
the approving person there): `mail` lets an account holding `create@mail:CampaignWrite` in the
mailbox's space (the profile `keeper`) cancel and delete a campaign and probe it.

Until a mailing is brought over, `progress` answers the state `upgrade_pending` with the reason,
`discard` tries the mailing again (again while rows or mails are still to delete, for 4 seconds at
most, then it answers the state; see the table above), and every other operation answers
`massmail.upgrade_pending` with the reason in `params.waiting`. The module never writes `status`
(a client neither: `massmail.module_only`).

**A mail that never goes out.** An approved mailing of an older version waits as long as one of
its mails may still go out (`queued:<mail>`, or `no_mailbox:<mail>` for a mail that names no
mailbox). If such a mail is stuck for good, the operator withdraws it at `mail`: for a mail with
the order to send, `mail:cancelCampaign` of its mailbox and campaign (or detaching
`mail:SendOrder`); a mail queued in the way of an older version, or one without a mailbox, is
deleted at `mail`. The next run of `watchUpgrade` then brings the mailing over.

## Known limits of this version

- **The count of mails and rows reads the whole mailing, once.** The call that marks a mailing
  prepared, and `skip` and `unskip` at a prepared one, count all its mails and rows (by
  `mailingId`, page by page): up to 5000 for the largest list. Every other order looks up only the
  lines it records.
- **A section of `mail` is `mail`'s.** `stepCancel` and the steps of discarding call
  `mail:cancelCampaign` and `mail:deleteCampaign` once per mailbox and call; each call does up to
  50 mails, as `mail` decides, not bounded by the time of the step.
- **Transaction hooks are not clocked.** The time of a step counts the orders the module writes;
  transaction hooks of other modules (if any) for the mails of a portion run after the module
  returns, at the end of the order. If they are slow, a step can still run past the kernel's time limit;
  it then writes nothing and is repeated.

- **No transaction over several calls.** Module code has no transaction of its own that spans
  several calls yet. So the preparation and the hand-over run portion by portion, each portion one
  order. Prepared mails are visible at `mail` before the preparation is complete. A hand-over
  stopped in the middle has handed over the portions before it: those mails keep their order (a
  stop pauses them, an ending withdraws what is not yet sent). `tx` is empty in every answer.
- **Module code cannot report a failure to the kernel.** A step that fails for good can only
  answer an error with `params.final: true`; the drone has to pass that on. Until the drone
  reports, the kernel knows nothing of the failure.
- **Numbers are counted by paging.** The kernel has no count. The numbers of a close and the
  check for mails still to send read the mails of the mailing page by page (200 per page).
  `progress` therefore shows the numbers of sending only once the mailing is closed.
- **`mail` must bring its part.** The module requires a version of `mail` with `compose` of a
  finished message (`original: {ticket, sha256}` and `key`), `mail:SendOrder`, the marker
  `mail:CampaignWrite`, and the campaign operations `pauseCampaign`, `resumeCampaign`,
  `cancelCampaign` and `deleteCampaign` (with `probe`). `requires` names the module, not a
  version, so the kernel does not check it; with a `mail` that lacks them the preparation fails.
  The hourly check needs `mail` 0.16.1 or later (first released as the pre-release
  `v0.16.1-alpha.1`), whose probe reports a refusal for missing rights as data,
  `{probe: true, allowed: false, reason, mailing, mailbox}` with perhaps a `hint` and without
  the counters and `deletable` (the module reads `allowed` before anything else; an allowed
  probe answers `allowed: true` beside them). Bad parameters (`mail.bad_params`) and errors of
  the host or the kernel still fail the call, so they never pass as a refusal. With an older `mail` a probe for a
  mailbox the carrier has no rights for fails the whole run, so no run that asks it ever
  completes. `discard` takes an answer whose
  `allowed` is not `true` (`false`, or not a boolean) as the refusal it was before: the step fails
  with the `reason` as its error, and nothing of it is written (no mail released or deleted). In
  the upgrade of old mailings (`watchUpgrade`, and `discard` of such a mailing) it does not fail the
  run: the mailing waits with the reason `error:<reason>`, nothing more is deleted for it, and it
  is tried again in its turn (see [the upgrade](#the-upgrade-from-030)).
- **The closing task is ended by `confirmClose` only.** The module `tasks` refuses `done` and
  `cancelled` for a task with a role (`tasks.status_reserved`). A closed mailing nobody confirms
  stays closed and is not frozen.
- **Four eyes compares one account.** `fourEyes` compares the approver with the account that
  created the mailing, and with nothing else: not with an agent that worked for the approver, and
  not with people who changed the mailing later.
- **Reading the rows that failed.** `progress` lists the first 100 rows without a mail with
  their reason or error; the others are `massmail:Row` objects of the mailing (profile `reader`).
  `preview` with the line of a row answers the error of that row.
- **Four eyes and `skip`.** Leaving rows out changes the prepared mails, but `fourEyes` still
  compares the approver with the creator of the mailing only.
- **A campaign that went at `mail` is noticed by the hourly check.** Until then the mailing
  shows `sending` (or `stopped`); nothing goes out meanwhile, as `mail` holds the mails of a
  cancelled campaign back.
- **Orders outside the hand-over are not counted by it.** Who may create `mail:SendOrder` at the
  mails can order single mails of an approved or stopped mailing; the count of the hand-over
  (`handOver.done`, the progress) then lags behind. `handed` of the close includes them.
- **A mailing is closed by the hourly check**, up to an hour after its last mail went out. One
  run writes at most 200 mailings and works for 6 seconds; with more work it takes several runs.
- **Old mailings left waiting come over at the pace of `watchUpgrade`.** It tries one waiting
  mailing of an older version every five minutes, in turn: with n waiting, each is tried every
  5·n minutes. A try reads at most 2000 unfrozen mails of the campaign and deletes at most 200
  that never went out (of a draft), or 200 rows of an older version. A campaign with more than
  2000 unfrozen mails that are not deleted (withdrawn ones, say) keeps its mailing waiting
  (`counting`) until `mail` freezes them. More than 20000 waiting mailings of an older version are an
  error of `watchUpgrade` (`massmail.too_many_open`). It reads only the mailings that wait, at
  most 20000.
- **A mailing with `status` but without `upgradeWaiting`** (one put back from elsewhere, a
  restore, after the upgrade ran) is not picked up by `watchUpgrade`. The upgrade hook of the
  next version of the module works it as new; until then `discard` brings one that is not
  approved over. An approved one has no way out until then (`discard` answers
  `massmail.approved`).
- **A draft of an older version without mails** is brought over without asking `mail`: an empty
  campaign of it that `mail` still holds is not deleted. If that campaign was cancelled, the
  preparation fails with `mail.campaign_cancelled`; `discard` the mailing (it deletes the
  campaign) and prepare it again.
- **Discarding works at most 20 mailboxes** of one campaign; with mails in more,
  `discard` answers `massmail.too_many_mailboxes`.

## Breaking changes against 0.3.0

A client, a drone or a tenant written against `0.3.0` breaks at these points.
[CHANGELOG.md](../../CHANGELOG.md) lists them as well.

1. **The state is no attribute.** `status`, `rows`, `loaded`, `checkedSeq`, `handedSeq`,
   `generator` and the other state attributes of the mailing are deprecated and empty at open
   mailings; `dispatcher` names the module's carrier from the first preparation on. The state follows from the subtypes; `progress` names it as `state`
   and answers a new set of fields.
2. **The list is an object of its own**, `massmail:RecipientList`. `acceptList` takes it in and
   answers `{mailing, list, state, prepared}`; `loadRecipients` stays as another name for it. A
   list is taken in only for a draft or after a failed preparation; a prepared mailing is
   discarded first.
3. **Rows are mails.** The preparation makes one mail per row at `mail`, carrying
   `massmail:Recipient`. `massmail:Delivery` is no longer written, and the filters `renderFailed`
   and `handFailed` are gone. The campaign key of a mail is the line of its row, no longer the id
   of a row; so is the tag `massmail-delivery`.
4. **A faulty row no longer stops the list.** A row with a bad address or without a To address
   becomes a `massmail:Row` with its error, and the mailing is `checked_with_errors`; the author
   leaves it out (`skip`) or takes another list in.
   `massmail.bad_rows` and `massmail.too_many_rows` are gone; a mailing takes 5000 rows.
5. **`stepPrepare` answers the step contract** `{more, tx, portion, progress}`; `mailing`,
   `prepare`, `task`, `reset`, `rendered` and `failed` are no longer in the answer. A portion is
   25 rows. `failPrepare` takes `kind` instead of `status`, counts nothing and answers
   `{rolledBack: false}`; the kernel counts failures.
6. **`approve` creates no generator** and takes no `autoSend`. It answers
   `{mailing, approval, state}`. The approver needs no right to send at `mail` any more;
   `massmail.not_sender` is gone.
7. **`sendBatch` is gone.** The operations drone hands over with `stepHandOver`, by attaching
   `mail:SendOrder`. There is no call of `mail:sendRendered`, no package, no dispatcher.
8. **`cancel` is gone.** `stop`, `resume` and `stop` with `final` replace it; before the approval
   `discard` does.
9. **`acknowledge` and `renderBatch` are gone** (`massmail.unknown_operation`).
10. **A change after the preparation** makes the mailing `changed`; `prepare` no longer checks it
    again. `discard` with `then: "prepare"` prepares it anew.
11. **A mailing with prepared mails is not deleted directly** (`massmail.has_deliveries`), an
    approved one never. A closed mailing is frozen once its author confirmed the closing task with
    the new operation `confirmClose`.
12. **Tasks** are `fix_list`, `fix_rows`, `prepare_again`, `approve` and `closed`. The kinds
    `prepare_failed`, `prepare_stalled`, `check_needed`, `rows_failed`, `handover_stopped` and
    `rows_not_handed` are gone. An order that leaves a mailing with a task that does not fit is
    refused (`massmail.task_mismatch`).
13. **Profiles.** New is `handover`, for the operations drone that hands over and ends;
    `preparer` reaches `massmail:Preparing` and `massmail:Discarding`. `author` and `approver`
    carry rights at `massmail:Stopping`.
14. **Filters.** `readyToPrepare` stays, with another condition; `readyToDiscard`,
    `readyToHandOver` and `readyToCancel` are new; `needsPrepare`, `preparing`, `handingOver`,
    `taskDue`, `renderFailed` and `handFailed` are gone.
15. **Errors.** New: `massmail.approved`, `massmail.has_deliveries`, `massmail.task_mismatch`,
    `massmail.duplicate_line`, `massmail.mails_mismatch`, `massmail.too_many_open`,
    `massmail.not_closed`, `massmail.not_stoppable`, `massmail.approval_mismatch`,
    `massmail.upgrade_pending`. Gone: `massmail.already_loaded`, `massmail.bad_rows`,
    `massmail.too_many_rows`, `massmail.not_dispatcher`, `massmail.not_sender`,
    `massmail.unknown`.
16. **Requirements.** Kernel 0.13.0 (pre-releases of 0.13.0 count), `mail` with `compose` of a
    finished message, `mail:SendOrder` and the campaign operations, `tasks`, and the operations
    drone for every list of more than 25 rows and for every hand-over.
17. **Data.** The upgrade brings mailings of 0.3.0 into this form
    ([the upgrade](#the-upgrade-from-030)); an approved mailing still being handed over must
    finish or be cancelled with 0.3.0 first.

## Breaking changes against 0.2.0

History: what broke with `0.3.0` for a client, a drone or a tenant written against `0.2.0`. The
operations and attributes named here are those of `0.3.0`; most are gone with `0.4.0` (see above).

1. **`loadRecipients` is called once** and answers `{mailing, prepare}`. `rows`, `loaded`, `left`,
   `skipped`, `columns` and `fields` are no longer in the answer; `progress` tells them.
2. **`loadRecipients` without `upload`** is `massmail.bad_params`.
3. **`loadRecipients` no longer refuses a faulty list.** `massmail.bad_list`, `bad_rows`,
   `missing_columns` and `too_many_rows` no longer come as a refusal; they stand as the error
   state in `prepare.error`. A list over 16 MiB is `massmail.list_too_large` in the error state, no
   longer `massmail.too_many_rows` as a refusal.
4. **`renderBatch` is gone** (`massmail.unknown_operation`). The operations drone checks the
   mails; `prepare` asks for a check again, `stepPrepare` does it by hand.
5. **Without the operations drone and without `stepPrepare` by hand, a list of more than 25 rows
   is not loaded.**
6. A second list is taken as long as no row is created.
7. The status `rendering` is no longer written; `progress` shows the check in `prepare`.
8. During a portion of the drone, a write of the mailing, `cancel` included, fails with
   `lock.held` and is repeated.
9. `approve` refuses with `massmail.loading` while the preparation runs, and with
   `massmail.changed` once someone changed the template after the check; `prepare` is needed then.
10. The first `cancel` answers `more: true` also when only the part of the preparation or a task
    is left to detach.
11. `requires` names `tasks`. Kernel 0.12.8 and `tasks` 0.7.0-alpha.11 or later were required
    then; this version requires `tasks` 0.8.0-alpha.1 or later (tested with 0.8.0-alpha.2).
12. The profiles `reader`, `author`, `approver` and `keeper` carry rights at `tasks:Task` and
    `massmail:Preparing`. New is `preparer`, for the account of the operations drone.
13. New state attributes, written by the module only: `checkFailed`, `failedRows`, `failedAckAt`,
    `handRestingSince`, `taskDue`. New part type `massmail:Preparing`, written by the module only.
    `listOptions` carries `filename` and `mediaType` as well; `listSha256` is the kernel's value.
14. The module has a schedule (`watch`, hourly).
15. A mailing can carry a `tasks:Task`. Whoever queries tasks finds mailings among them; the
    `subject` names the state and a detail, not the name of the mailing.
16. Whoever writes `status` or `subject` under the key `tasks:Task` at a mailing is no longer
    refused by the hook of the mailing.

## Breaking changes against 0.1.0

History: `0.1.0` was the version with its own sending queue. A client or drone written against
`0.1.0` broke at these points with `0.2.0`. The operations named here are those of `0.2.0`.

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
   and writes no rows; it must be called again while `more` is true to cancel the mails already
   handed over (further calls answer `{mailing, status, cancelled, more}`), unless the generator
   does it.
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
18. A mailing created past `createMailing` must name its author in `createdBy`; `fromName` and
    `replyTo` are checked as `mail` takes them; the assets of a mailing and its letterhead hold at
    most 8 MiB together.
19. `failed` at a row means that `mail` refused its mail at the hand-over (`error` says why); in
    0.1.0 it meant that sending had failed. Whether a mail was sent is its `sendStatus` at
    `mail`.
20. `progress` counts the rows only as `pending`, `rendered`, `renderFailed` and `failed`; the
    mails and their sending state are counted at `mail` with `mails: true`.
21. Rows are handed over only by `sendBatch`, by the person who approved (by default through the
    generator `approve` creates); `massmail.not_dispatcher` now names a caller of `sendBatch` who
    is not the mailing's `dispatcher`.
22. A mailing that names a generator cannot be deleted, nor its type detached
    (`massmail.mailing_fixed`); stop it and call `cancel` until `more` is false first. The new
    state attributes of a mailing (`checkedSeq`, `loaded`, `listOptions`, `sender`, `handedSeq`,
    `handedAt`, `generator`) are written by the module only.
23. `mail` 0.13.6 or later is required; the approver needs `mail:importer` or `mail:clerk`
    besides `massmail:approver`.
24. There is no migration of data: mailings of version 0.1.0 are cancelled or deleted before the
    update.
