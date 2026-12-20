# Operations, hooks, filters and errors

The operations run in the caller's identity (`POST /v1/modules/massmail/ops/<op>` with a JSON body
and a bearer token). Steps marked *(system)* write as the module's carrier `system` after the
operation checked the caller. The declaration is [`i3cm/module.ts`](../../i3cm/module.ts), the code
[`ops/logic/src`](../../ops/logic/src). Files travel only through pickup tickets of the kernel: send
the file with an upload token (`POST /v1/upload-tokens`), then pass the ticket (`tk_…`), as `upload`
to `loadRecipients` and as `ticket` to the kernel's `content` operation.
[walkthrough.md](walkthrough.md) shows every call with `curl`.

The module builds and sends no message itself: the person who approved a mailing hands its mails
over to the `mail` module with `sendBatch`, and `mail` queues, sends and keeps them. By default
`approve` creates a [generator](#the-generator) that calls `sendBatch` once a minute in that
person's identity; the person may also call it by hand. A mailing is stopped
[in two steps](#stopping-in-two-steps) with `cancel`.

## Operations

| Operation | Parameters | Result |
|---|---|---|
| `createMailing` | `name`, `mailbox` (id of a `mail:Mailbox`), `subject`, `body`, and `toColumns` or `to` (at least one of the two must name a To address); optional `letterhead`, `room`, and every other template and recipient attribute of [`massmail:Mailing`](types.md#massmailmailing) | `{mailing, fields}`: the new mailing (`draft`) and the columns the template uses |
| `loadRecipients` | `id`, `upload`; optional `filename` (default `recipients.csv`), `mediaType`, `format` (`csv`, `xlsx`, `ods`, `json`; else from name and type), `delimiter`, `sheet` | `{mailing, prepare, task?}`: [takes the list in](#taking-a-list-in), called once. A list of at most 25 rows and 256 KiB is loaded and checked within the call *(system)*; any other list is [prepared in portions](#preparing-a-list-in-portions) |
| `preview` | `id`; optional `line` (of the list) or `row` (an object of column → value). With neither, the first row of the loaded list | `{subject, html, text, images, to, cc, bcc, attachments, size, warnings}`; nothing is stored |
| `prepare` | `id` | `{mailing, prepare, task?}`: asks for the [preparation](#preparing-a-list-in-portions) of a draft with a list taken in (`listSha256`), or takes it up again after its error state; up to 25 loaded rows are checked within the call, otherwise the part `massmail:Preparing` is attached *(system)* |
| `stepPrepare` | `id` | `{mailing, more, prepare, task?, reset?, rendered?, failed?}`: the next portion of the [preparation](#preparing-a-list-in-portions) *(system)*; call until `more` is not `true`. A final error of the list is written at the part and answered with `more: false` |
| `failPrepare` | `id`, `status` (`retry` or `failed`), `errorId`, `description`; `error` and `hint` are taken and ignored | `{mailing, prepare, task?}`: reports a portion that failed; counts the tries, and with `failed` or the third try puts the preparation into its error state *(system)* |
| `progress` | `id`; optional `mails` (`true` or `false`, default `false`) | `{mailing, status, rows, loaded, checked, handedSeq, handed, dispatcher, generator?, generatorState?, deliveries, checkFailed, failedRows, failedAckAt?, handRestingSince?, task?, prepare, mails?}`: rows loaded, rows checked (`checkedSeq`), the hand-over pointer, the rows handed over (`handedSeq` less the rows that failed at the hand-over), the dispatcher, the generator while there is one with its `state` (`active` or `resting`) and `failures` in a row, the number of rows per status (`pending`, `rendered`, `renderFailed`, `failed`), the rows that failed at the check and at the hand-over, and the [task](#tasks) of the module as `{state, subject, role}` while one hangs (read as the carrier; when that read fails, `task` is left out and `progress` answers all the same), the [preparation](#the-answer-prepare) as `prepare`; `status` `rendering` is shown as `draft`; with `mails: true` also `mails: {queued, sent, failed, cancelled}`, the mails of the mailing at `mail` by sending state |
| `approve` | `id`, `count` (the number of checked mails the caller looked at); optional `autoSend` (`true` or `false`, default `true`) | `{mailing, approved, dispatcher, generator?, task?}`: creates the approval in the caller's identity, with `autoSend` a generator in the caller's identity, and sets the mailing to `approved` with the caller as `dispatcher` *(system)*; queues nothing |
| `sendBatch` | `id`; optional `limit` (default and at most 20), `giveUp`, `resume` (`true` or `false`, default `false`) | `{mailing, status, handed, existing, failed, handedSeq, rows, more, results, resumed?, task?}`: hands the next rows to `mail:sendRendered` in one package (caller), then moves `handedSeq` behind them and counts the rows that failed in `failedRows` *(system)*; call until `more` is false. At a cancelled mailing: `{mailing, status: "cancelled", cancelled, more}`, see [stopping](#stopping-in-two-steps) |
| `cancel` | `id` | first call: `{mailing, status: "cancelled", handedSeq, more}`, writes only the status of the mailing *(system)*; every further call: `{mailing, status: "cancelled", cancelled, more, task?}`, cancels up to 50 mails at `mail` (caller), once nothing is left there removes the generator, and, whatever `more` says, detaches the part of the preparation and the task *(system)*; see [stopping](#stopping-in-two-steps) |
| `watch` | none (the kernel adds `scheduled`) | the module's [hourly check](#the-hourly-check-watch), run by the kernel as the carrier `system`; anyone else gets `massmail.module_only`. Answers `{candidates, visited, written, skipped, left}` |
| `acknowledge` | `id` | `{mailing, acknowledged, task?}`: at an approved mailing whose rows are all handed over and some failed, records `failedAckAt` *(system)*, which ends the task `rows_not_handed`; `acknowledged: false` and nothing written otherwise |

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
  every later write, and the check of the mails and `approve` refuse a mailing that breaks it.
- **`loadRecipients`** takes a list in; see [Taking a list in](#taking-a-list-in).
- **Order of the rows.** Rows are numbered `seq` from 1 without gaps: rows that name no file in
  `attachmentColumn` first, then by the normalized name of the file (`./a.pdf` and `a.pdf` are the
  same), within that by line. Rows naming the same file follow each other, so they can share a
  package at the hand-over. Rows are checked and handed over in this order, not in the order of
  the list.
- **Values and addresses.** A list with any unusable line ends its preparation as a whole in the
  error state `massmail.bad_rows`, which names the first 20 lines by number and column. Values are
  trimmed; line breaks inside a cell are kept (`\r\n` and `\r` become `\n`), tabs become spaces,
  other control characters are removed. An address cell is made one line, then split at `,` and `;`;
  each part is bare or `Name <address>`, of which only the address is kept. An address is what
  `mail` takes: exactly one `@` with something on both sides, printable ASCII only, none of
  `<>,;:"()[]\`.
- **`preview`** takes `row` when both `row` and `line` are given. It does not need the sender
  address of the mailbox. A `line` that is not in the list,
  or no parameter before a list is loaded, is `massmail.no_line`. `size` is counted as `mail`
  counts it: the base64 length (4·⌈n/3⌉ bytes) of HTML, text, images and attachments. `images`
  lists `cid`, `filename`, `mediaType` and `bytes` of each inline image; `attachments` the file
  names as the recipient sees them: the file name of the content, or `attachment-<n>` (its
  place among the attachments of the mail) when the content has none, as `mail` names it.
- **The check** of the mails (a portion of `stepPrepare` in phase `check`, or the short ways of
  `loadRecipients` and `prepare`) takes each pending row as one entry for `mail`: it builds the
  parts, checks them against the rules of `mail` (addresses, at most 100 recipients, a subject,
  no control characters in a header, no SVG image, at most 100 images and 50 attachments, the
  size) and stores the subject, the size (`bytes`), the per-row file (`file`) and a hash of the
  parts (`partsHash`) at the row; it stores **no message**. A row that fails becomes
  `renderFailed` with the reason in `renderError`. The mailing keeps the pointer `checkedSeq`:
  every row up to it is checked, every row after it is `pending`. A portion reads only the next
  rows after it, at most 25, checks them in `seq` order and moves the pointer behind them; it
  stops early after about two seconds, but always checks at least one row. A draft whose
  `renderedHash` is empty (a change the hook `noteChange` saw) counts as changed. Each file of the
  mailing is read and hashed at most once per call. A row missing from the expected range is
  `massmail.changed`. The ids of the mailing and of the row become `campaign` and `key` at `mail`
  and the values of the SES tags: they must be ASCII letters, digits, `_` and `-`, fewer than 256
  characters (never `|`), else the row fails. The ids the kernel gives are UUIDs and always fit.
- **Assets.** Every call that builds or checks mails (`preview`, `loadRecipients`, `prepare`,
  `stepPrepare`, `approve`, `sendBatch`) reads and hashes all assets of role `asset` and
  `attachment` of the mailing and its letterhead. They may hold at most 8 MiB together
  (`massmail.too_many_parts`, checked by the size the kernel gives before anything is read), so that
  the work of a call before its first mail stays bounded. A per-row file (role `file`) is read only
  for the rows that name it, and not at all when it is larger than a mail can be (the row fails with
  `massmail.too_large`).
- **A change** of anything the mails are built from (template, letterhead, assets, list, the
  sender address of the mailbox, `fromName`, `replyTo`) needs a new check: `prepare` asks for it
  (a change of the template, the recipients, the mailbox or the letterhead empties `renderedHash`
  at once, see [`noteChange`](#hooks)). The next portion is then a reset: it only sets up to 50
  checked or failed rows back to `pending`, from the pointer down, and answers `reset`; the
  portions after it check again. A loop until `more` is not `true` covers both.
- **`approve`** is accepted only from an account of a person (`base:PersonAccount`) who may create a
  `massmail:Approval` (else `rights.denied`, status 404, with the hint to ask for
  `massmail:approver`), and only on a `draft` (also `rendering`) whose list is loaded completely and
  not being prepared (`massmail.loading`) and whose rows are exactly the ones loaded, numbered 1 to
  `rows` with each number once (`massmail.changed`), all checked, none failed, with a fingerprint
  that is set (`massmail.changed` when it is empty: changed since the check, or never checked; its
  hint names `prepare`) and unchanged, and a matching `count`. The mailbox must have a sender
  address (`massmail.no_sender`), and the caller must be allowed to create mails at the mailbox
  (`mail:importer` or `mail:clerk`; `massmail.not_sender`), so that no mailing is approved that
  nobody can hand over. `fromName` and `replyTo` must be values `mail` takes
  (`massmail.bad_params`). With `fourEyes` the author is refused: the account in `createdBy` and the
  account the kernel records as the creator of the mailing; a mailing without `createdBy` is not
  approved at all with `fourEyes` (`massmail.four_eyes`). An account the carrier cannot read as a
  `base:PersonAccount` is no person (`massmail.human_required`). It is called once; a second call is
  `massmail.not_approvable`. In one order it creates the approval in the caller's identity, with the
  fingerprints of the rows in blocks of 20 (`rowHashes`, see [types](types.md#massmailapproval)),
  and sets the mailing to `approved` with `approvedBy` and `dispatcher` the caller, `sender` the
  mailbox's sender address and `handedSeq` 0. It is the one operation that reads every row of a
  mailing. Unless `autoSend` is `false` it also creates the [generator](#the-generator), in the
  caller's identity, and records its id in `generator`; all of it is one order, so a failed approval
  leaves no generator behind. With `autoSend: false` there is none, and the approver calls
  `sendBatch` directly.
- **`sendBatch`** is described in [Handing over](#handing-over-sendbatch) below.
- **`cancel`** stops a mailing in any state, in [two steps](#stopping-in-two-steps). It may be
  called by anyone who may write the mailing (`massmail:author`) and by the mailing's
  `dispatcher`, the person who approved it, who holds only read on it with `massmail:approver`
  and would otherwise have no way to stop a generator running in their name. Anyone else gets
  `rights.denied`.
- **`acknowledge`** may be called by the mailing's `dispatcher` and by anyone who may write the
  mailing (else `rights.denied`). It accepts the rows that failed at the hand-over: at an approved
  mailing with `handedSeq = rows`, `failedRows > 0` and no `failedAckAt` it records `failedAckAt`
  at the version read and brings the task in step (`rows_not_handed` is detached). Anything else,
  a second call included, writes nothing and answers `acknowledged: false`. A task with a role
  cannot be closed in the lists of `tasks`; this is how that one ends.
- **`progress`** reads only the rows that failed: the counts of `pending` and `rendered` come from
  `loaded` and `checkedSeq`. With `mails: true` it also counts the mails of the mailing at `mail`
  (`mail:Mail` with `campaign` the id of the mailing) by `sendStatus`, in the caller's identity: a
  mail the caller may not read does not count. The kernel has no count, so this reads every mail of
  the mailing as a whole object, in pages of 500, once per state: for 2000 mails at least four
  queries and 2000 objects read. Leave it off when only the rows matter. `generatorState` comes from
  the kernel's list of the module's generators; when the generator is gone or the list cannot be
  read, the field is left out, and that is no error. When `handedSeq` stands still for several
  minutes, the generator rests or its runs fail: call `sendBatch` by hand, and its error is the
  cause.

## Taking a list in

`loadRecipients {id, upload, filename?, mediaType?, format?, delimiter?, sheet?}` is called once
per list. It does only what is bounded whatever the list holds, and refuses only what the caller
can mend; an error in the list is no refusal but the [error state](#preparing-a-list-in-portions)
of its preparation.

1. **Refusals**, in this order: no `upload` (`massmail.bad_params`, `param: "upload"`; the hint
   names `prepare` and `progress`), no right to write the mailing (`rights.denied`), no draft
   (`massmail.not_draft`), rows created already (`massmail.already_loaded`, 409).
2. **The list becomes the content of the mailing**, in the caller's identity; this is the first
   write of the call. The mailing is then read again as the carrier: the kernel names
   `content.size` and `content.sha256` of what was just taken, and that SHA-256 is kept as
   `listSha256`.
3. **The short way, in memory.** A content of at most 256 KiB is read once as the carrier, and
   the list is read and checked as a whole (columns, addresses, the order of the rows). With at
   most 25 rows every mail is built as well. A larger content is not read at all. Nothing is
   written on the way, so a failed read cannot abort the call. Three outcomes:
   - **everything worked:** the rows are created with the attributes of the list, and then, at
     the version this gives, checked and written with their results and the fingerprint; no part,
     and the task follows (`approve`, or `rows_failed`). The mails are built a second time with
     the ids of the rows, which are part of what is handed over;
   - **a final error of the list** (the table under [Preparing](#preparing-a-list-in-portions)):
     the part `massmail:Preparing` is attached in its error state, no row is created, the author
     gets `prepare_failed`;
   - **anything else** (more than 256 KiB, more than 25 rows, a read that failed at the content or
     at an asset, more than about 2 s): nothing of the short way is kept.
4. **Without the short way** the carrier writes `listSha256` and `listOptions` (`format`,
   `delimiter`, `sheet`, `filename`, `mediaType`), empties `rows`, `columns`, `skipped`,
   `loaded`, `checkedSeq`, `checkFailed` and `renderedHash`, and attaches the part (or sets a part
   that hangs back to work). The operations drone prepares it from there.
5. **A new list** replaces one taken in before on the same way, as long as no row is created: after
   an error state of the list, or before the first portion. Once rows exist, a new list needs a
   new mailing.

The answer is `{mailing, prepare, task?}` in every case; `rows`, `loaded`, `columns` and the
counts are in [`progress`](#operations). If the write of step 4 fails, the whole call is undone,
the content of step 2 included.

## The answer `prepare`

`loadRecipients`, `prepare`, `stepPrepare`, `failPrepare` and `progress` answer the state of the
preparation in one object, `prepare`:

| Field | When | Meaning |
|---|---|---|
| `state` | always | `none`: no part, and the list is checked (or there is none); `needed`: no part, a list taken in, `renderedHash` empty: `prepare` asks for a check; `working`: the part hangs, a portion may run; `waiting`: the part hangs after a reported try, until `retryAfter`; `failed`: the part is in its error state |
| `phase` | while the part hangs | `list` (no `rows` yet), `load` (`loaded < rows`) or `check` |
| `since` | while the part hangs | `prepareSince`: when it was attached, asked for again, or its last portion worked |
| `tries` | after a reported try | `prepareTries`, the tries in a row that failed |
| `retryAfter` | after a reported `retry` | `prepareRetryAfter`, the earliest next portion |
| `error` | after an error | `{error_id, description}`, taken apart from the attribute `prepareError`, which is the string `<error_id>: <description>` |

Only `stepPrepare` answers `more` as well.

## Preparing a list in portions

A list that did not take the short way is prepared in portions while the part
`massmail:Preparing` hangs at the mailing ([types](types.md#massmailpreparing)). The operations
drone of [i3cm-drones](https://github.com/i3cm-org/i3cm-drones) (0.4.0 or later) works through it
with an account that holds the profile `massmail:preparer`; without the drone, anyone who may write
the mailing does the same by hand.

1. **`prepare {id}`** asks for it. Only at a draft (`massmail.not_draft`), by someone who may write
   the mailing (`rights.denied`), with a list taken in: the content of the mailing and its SHA-256
   in `listSha256` (`massmail.no_rows` otherwise). It is for a draft from before the preparation,
   after a change, after `massmail.changed` at `approve`, and after the error state. A part that
   hangs gets `prepareSince` now, and in its error state tries, error and status are emptied. A
   mailing without the part whose rows are all loaded and at most 25 is checked within the call,
   in memory, and the results are written in one order without the part; a mailing checked
   completely and unchanged writes no row. Otherwise, or when the check within the call does not
   work out (a read that fails, the template, the time), the part is attached with
   `prepareSince` now.
2. **`stepPrepare {id}`** does the next portion; the drone calls it until the answer carries no
   `more: true` (`more` is always a JSON boolean). The work follows from the mailing alone:

   | Phase | When | One portion |
   |---|---|---|
   | `list` | `rows` empty | read the content as the carrier (not at all above 16 MiB, by `content.size`), check it against `listSha256`, read and check the whole list as the short way of `loadRecipients` does, order the rows by file; write `columns`, `rows`, `skipped`, `listOptions` (with the column settings it used) and the first up to 40 rows |
   | `load` | `loaded < rows` | the next up to 40 rows, with the options of phase `list` |
   | `check` | every row loaded, not every row checked, or changed since | [the check](#operations): after a change (an empty or different fingerprint) up to 50 checked rows set back from `checkedSeq` down first (`checkFailed` 0); else up to 25 rows from `checkedSeq` on, about 2 s, at least one; `checkFailed` counted on |
   | done | `checkedSeq = rows`, fingerprint unchanged | a missing `checkFailed` (a draft checked before it existed) counted from the rows; the part detached |

   The portion that checks the last row detaches the part as well; the answer is `more: false`
   and the task of the mailing follows (`approve` or `rows_failed`). Every portion reads the
   mailing as the carrier and writes at the version it read (`expectVersions`), so a portion
   repeated after a lost answer creates or checks nothing twice; one that lost a race fails with
   `version.changed` or `order.retry` and is repeated. Every portion that works sets
   `prepareSince` to now and empties `prepareTries`, `prepareRetryAfter` and `prepareError`. At a
   mailing that is no draft any more (cancelled), `stepPrepare` and `failPrepare` detach the part
   without counting a try, and `stepPrepare` answers `more: false`.
3. **Final errors of the list** are written by the portion itself: `prepareStatus: failed`,
   `prepareError` as `<error_id>: <description>`, the task `prepare_failed` to the author, and
   the answer is 2xx with `more: false`. No row is created.

   | `error_id` | Cause |
   |---|---|
   | `massmail.list_too_large` | the content is larger than 16 MiB (from `content.size`, not read), or the kernel refuses to give it |
   | `massmail.bad_list` | the list cannot be read (format, sheet, delimiter); names the line where the reader gives one |
   | `massmail.missing_columns` | columns of the template or of the column settings are missing; names them |
   | `massmail.bad_rows` | unusable lines; names the first 20 by line number and column |
   | `massmail.no_rows` | no row is left |
   | `massmail.too_many_rows` | more than 2000 rows |
   | `massmail.changed` | the content is not the one taken in (`listSha256`), or gives another number of rows |

   `prepareError` names line numbers and column names only, never a value of the list (no
   address, no cell): whoever holds `reader` reads the part, and the code goes into the subject of
   the task. The way out is a new list (`loadRecipients`, as long as no row is created), a
   corrected mailing and `prepare`, or a new mailing. `massmail.changed` in phase `load`, when
   rows exist already, leaves only a new mailing.
4. **Passing errors** (a failed read, `module.timeout`, an error of the kernel, a lost race)
   abort the portion and write nothing. The drone repeats it or reports it with **`failPrepare
   {id, status, errorId, description}`**: `status` `retry` counts a try (`prepareTries`) and sets
   `prepareRetryAfter` to now + 60 s × tries; `failed`, or the third try, sets `prepareStatus:
   failed` and the task `prepare_failed`. `errorId` outside `^[a-z0-9_.]{1,64}$` is kept as
   `massmail.unknown`. A `status` other than these two is `massmail.bad_params`; the parameters
   `error` and `hint`, which the drone sends along, are taken and ignored. Phase `list` writes only
   once it has read and checked everything, so a portion that runs out of time leaves nothing
   behind, and after three tries the error state names `module.timeout`. Errors of the template,
   the sender address or the assets (`massmail.bad_template`, `massmail.no_sender`,
   `massmail.too_many_parts`, …) are not passing, but they take the same way: the portion fails
   with them, the drone reports them, and after three tries, about three minutes, the error state
   names them. A person calling `stepPrepare` by hand gets the error at once.
5. **Order of the checks** of `stepPrepare` and `failPrepare`: the mailing is read as the carrier;
   no mailing is `massmail.not_a_mailing` (404); no part, or the part in its error state, is
   `massmail.not_preparing` (409); only then the right: write on `massmail:Preparing` (the drone)
   or on `massmail:Mailing` (a person), else `rights.denied`. The drone holds no right at a
   mailing without the part and hears `not_preparing`, which it takes as done.
6. **Rows that cannot be built** (`renderFailed`) are no error of the preparation: the check runs
   to its end, the part is detached and the task is `rows_failed`.
7. **The status `rendering`** is not written any more; a draft of 0.2.0 may still carry it, and
   every write of the module at such a mailing sets `draft`.
8. **Locks.** The drone locks the mailing for one portion (about half a second) and gives the lock
   up for at least a second between portions. In that gap the author writes and `cancel` runs;
   the next portion then meets `version.changed` or `lock.held` and is repeated. A write that falls
   into a portion gets `lock.held` and is repeated. 2000 rows take about 130 portions, with the
   pauses about four minutes.
9. **Without the drone and without a hand** the preparation stands still. The [hourly
   check](#the-hourly-check-watch) gives the author the task `prepare_stalled` when `prepareSince`
   is older than 60 minutes; a working drone renews it with every portion. `approve` refuses with
   `massmail.loading` while the part hangs; `cancel` and the hourly check detach it from a
   cancelled mailing.

## Handing over: `sendBatch`

1. **Who.** Only the account in `Mailing.dispatcher` may call it, and that is always the person
   who approved (`massmail.not_dispatcher`, 404, for anyone else). The call runs in that
   person's identity, with the rights the person has at the time, whether the generator calls it
   or the person. `mail` checks again at every package that the mailing is approved and that the
   caller is its dispatcher. The parameters are checked before anything else
   (`massmail.bad_params`).
2. **A cancelled mailing** is only cancelled at `mail`: one `mail:cancelCampaign {mailbox,
   campaign}` in the caller's identity, answered `{mailing, status: "cancelled", cancelled,
   more}`. When `more` is false, the generator is removed. Nothing is handed over; `giveUp` and
   `resume` do not apply there and are ignored (the answer has no `resumed`).
3. **What is checked first.** The mailing must be `approved`, with exactly one approval whose
   fingerprint is the mailing's and which holds the fingerprints of the rows
   (`massmail.not_approved`). The caller must be able to read the mailbox
   (`massmail.not_readable`), and its sender address must still be the one at the approval
   (`massmail.changed`).
4. **The rows.** The next rows are those after the pointer `handedSeq`, at most `limit`. The call
   reads, as the carrier, the blocks of 20 rows they lie in (at most two blocks, 40 rows): these
   must be exactly the rows numbered there, each once, and their fingerprints must equal the
   approval's (`rowHashes`); the next rows must be `rendered`. Otherwise nothing is handed over
   and the call fails with `massmail.changed`, naming `seq` or `block`: a row was deleted, added,
   replaced or changed after the approval.
5. **Giving up a row.** With `giveUp: true` the next row becomes `failed` with `error`
   `massmail.given_up: given up by the dispatcher`, the pointer moves past it, and nothing is
   handed over; the answer has this one row in `results`, with `error`. This is for a row that
   fails even alone (see the rules below); it does not help when the rows of a block no longer
   match.
6. **A package.** The next row, then the following ones as long as they name the same per-row
   file (or none), their sizes (`bytes`) stay within 2 097 152 bytes together, and the package
   within `limit`. When every row names a file of its own, every package is one mail.
7. **Built again.** Template, letterhead, assets, list, mailbox and sender address are read again
   and must give the fingerprint of the approval (`massmail.changed`); template or assets that can
   no longer be used are `massmail.render_failed` without `delivery`. Every mail of the package is
   built again from them and the row: its hash must equal the `partsHash` checked before the
   approval, and it must name the per-row file stored at the row and the same attachments as the
   first mail of the package (`massmail.changed`, with `delivery` and `line`); a row that can no
   longer be built is `massmail.render_failed` (422). Either way nothing is handed over. After
   about two seconds the package ends with the mails built so far, at least one.
8. **The call.** One `mail:sendRendered` in the caller's identity with the mailbox, `campaign`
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
9. **All or nothing.** The call and the module's own bookkeeping are one order of the kernel:
   either the mails are queued at `mail` and the pointer (`handedSeq`, with `handedAt`) stands
   behind them, or nothing happened. A handed-over row is not written; it stays `rendered`. A
   call writes the mailing and the rows `mail` refused, nothing else. With the last row the
   generator is removed and `generator` cleared in the same order. If the kernel refuses to
   remove it (an error other than `generator.not_found`, which counts as removed), the whole
   order is discarded, the package at `mail` included, and the call is repeated.
10. **Results.** An entry `mail` refuses (`{error}`, for example `mail.item_too_large`) makes its
   row `failed` with `error` (`<error_id>: <description>`); the other rows of the package are
   handed over and the pointer moves over the whole package. A failed row is not tried again; the
   filter `handFailed` finds it; it is not sent later, only a new mailing reaches its recipient.
   A key `mail` had queued already (`existing`) counts as handed over, whatever has become of
   that mail since; its result names the mail queued first and its `sendStatus` (`queued`,
   `sent`, `failed` or `cancelled`). An answer without one result per entry is
   `massmail.bad_answer` (422) and aborts the order.
11. **The answer.** `handed` counts the rows whose mail is now queued at `mail` (`existing` of them
   were queued before), `failed` the rows refused; `results` holds `{delivery, line, seq}` per row
   with `mail` and `messageId` (and `sendStatus` for an existing one) or `error`. `more` is true
   while `handedSeq` is below `rows`; a call after the last row hands nothing over and does not
   call `mail` (it only removes a generator still named). With `resume: true` the call first
   hands its own package over like any other; then, when `more` is still true, it sets the
   mailing's generator to `active` (which also clears its count of failures) and answers
   `resumed: true`, whether the generator was resting or not. `resumed` is false when the mailing
   has no generator any more or `more` is false. The generator runs again at its next full
   minute.

### Rules for the caller

| Case | Effect | What to do |
|---|---|---|
| `module.timeout`, an error of the kernel, a 5xx | the order is aborted; nothing was written, neither at `mail` nor here | repeat the same call; after two failures halve `limit` (from 20 down) |
| `limit: 1` fails twice | as above | `sendBatch {id, giveUp: true}`, then go on |
| `version.changed`, `order.retry`, `tenant.busy`, `lock.held`, `generator.running`, `mail.duplicate`, `integrity.not_unique` | a second call ran at the same time, or the kernel was busy | repeat the same call |
| `mail.campaign_not_released` (409) | the mailing is not approved (also: cancelled), does not name the caller as dispatcher, or cannot be read | do not repeat; check its state and the rights |
| `mail.not_sender` (404) | the caller lost the right to create mails at the mailbox | do not repeat; give `mail:importer` or `mail:clerk` |
| `mail.too_many_items` | should not happen (a package stays within the limits of `mail`) | halve `limit` |
| `massmail.changed`, `massmail.render_failed` | something changed after the approval | do not repeat; put it back, or cancel the mailing; a single row that can no longer be built, with `giveUp`. When the rows of a block no longer match (`seq`, `block`), `giveUp` does not help: cancel |
| `massmail.not_readable` | the caller cannot read the mailbox (the kernel answered `rights.denied` or `object.not_found`; any other error of the kernel passes unchanged) | do not repeat; give read on the mailbox (`mail:mailboxUser`) |
| `massmail.bad_answer` (422) | the answer of `mail` does not fit the request; the order is aborted | do not repeat; check the version of `mail` |
| `{error}` of an entry | that row is `failed`, the others are handed over | nothing; the row is in `handFailed` |
| `massmail.not_dispatcher`, `massmail.not_approved`, other 4xx | the order is aborted | do not repeat |

Repeating is safe: a repeated call picks the same rows with the same keys, and `mail` never
queues a key twice. Two loops side by side cannot hand a row over twice either: the later order
fails at the key at `mail` or at the version of the mailing and is discarded as a whole; so the
generator and a loop by hand may run at the same time. With one file per recipient every package
is one mail, and a loop by hand hands over one mail per call.

Only a caller who chooses the parameters can halve `limit` or give a row up: a failed call aborts
the order, and `sendBatch` can keep nothing from it. The generator calls with fixed parameters
(`{id}`, to which the kernel adds `scheduled`, the time of the run; so `limit` 20); after three
failed runs in a row the kernel lets it rest. The person who approved then calls `sendBatch` by
hand, with a smaller `limit` or `giveUp`, and sets the generator going again with `resume: true`.

### The generator

`approve` (unless `autoSend` is `false`) creates a generator of the kernel in the approver's
identity: `{"action": "create", "rrule": "FREQ=MINUTELY", "target": {"op": "massmail:sendBatch",
"params": {"id": <mailing>}}, "name": "massmail <mailing>"}`. Its id is in `Mailing.generator` and
in the answers of `approve` and `progress`.

- **It runs as the person who approved**, with that person's rights at the time of each run, once a
  minute (the finest rule the kernel has), one package of up to 20 rows per run: 20 rows a minute,
  2000 rows in 100 minutes (as measured). A package is smaller when the mails are large: with an
  attachment of 120 KB for everyone, 12 rows fit into the 2 MiB of a package. A run is a `sendBatch`
  like any other and follows the same checks; it never hands over what was not approved.
- **It removes itself.** The `sendBatch` that hands over the last row removes it and clears
  `generator` in the same order; so does a `sendBatch` at a cancelled mailing once `mail` has
  nothing left to cancel (`more` false), and any `sendBatch` after the last row that still finds
  one.
- **A passing conflict is no failure.** A run that meets `lock.held`, `lock.expired`,
  `version.changed`, `order.retry` or `tenant.busy` writes nothing and counts nothing toward the
  three failures; the kernel runs the occurrence again at a later pass while it is still the due
  one (kernel documentation, generators). Kernel 0.12.8 answers a write that met a concurrent
  write mostly with `order.retry`, not `version.changed`.
- **It rests** after three failed runs in a row (a rule of the kernel), for example when something
  changed after the approval (`massmail.changed`), or the person lost a right. A resting
  generator does nothing; `progress` shows it (`generatorState`), and within an hour the
  [hourly check](#the-hourly-check-watch) sets `handRestingSince` and gives the dispatcher the
  task `handover_stopped`. The person calls `sendBatch` by
  hand (see the rules above) and sets it going again with `resume: true`; or stops the mailing.
  Tenant administrators see the notice of a failing generator (`GET /v1/generators/notices` of
  the kernel) and may resume it there.
- **Only the module removes it.** A generator of a module can be changed and removed by the
  module's code only, not by the person it runs as and not by a tenant administrator. It goes
  with the last row, or when a stopped mailing has nothing left at `mail`: a resting generator of
  a stopped mailing is removed by a further `cancel` (or a `sendBatch` of the dispatcher) that
  gets `more: false` from `mail`.
- **A mailing with a generator is not deleted.** The hook `checkMailing` refuses deleting it, and
  detaching its type, while `generator` is set (`massmail.mailing_fixed`); otherwise the
  generator would be left without anyone able to remove it. Stop the mailing, call `cancel` again
  until `more` is false (`progress` then shows no `generator`), then delete it.
- **One file per recipient.** A package ends where the per-row file changes; when every row names
  its own file, every run hands over one mail, one per minute. For such mailings call `sendBatch`
  in a loop by hand (about 0.7 s per call, some 80 rows a minute, as
  [measured](../architecture.md#measured)); the generator may run beside it.

With `autoSend: false` there is no generator, and the approver calls `sendBatch` in a loop until
`more` is false.

### Stopping in two steps

**Rule for the caller: after the first `cancel`, call `cancel` again at once until `more` is
false; until then mails already queued at `mail` keep going out.** Repeat the call on
`version.changed`, `lock.held`, `order.retry` and `tenant.busy`; stop the loop on any other
error:

```sh
while :; do
  r=$(curl -sS -X POST -H "$AUTH" -H "Content-Type: application/json" \
    -d "{\"id\": \"$MAILING\"}" "$SERVER/v1/modules/massmail/ops/cancel")
  case "$(echo "$r" | jq -r '.error_id // empty')" in
    version.changed|lock.held|order.retry|tenant.busy) continue ;;
    "") [ "$(echo "$r" | jq -r .more)" = false ] && break ;;
    *) echo "$r" >&2; break ;;
  esac
done
```

What to expect: a stop holds back only what has not gone out yet. When the mailbox sends without
throttling, a whole package (up to 20 mails) may be sent before the stop reaches it. Whoever must
be able to hold back more hands over by hand with a small `limit` (`approve` with `autoSend:
false`, then `sendBatch {id, limit}`).

1. **The first `cancel`** (the mailing is not `cancelled` yet) writes only the mailing's status, as
   the carrier, and does not call `mail`: a failed call would take the stop back, and the stop must
   always succeed. From then on `sendBatch` hands nothing over, and `mail` takes no further mail of
   the mailing (`sendRendered` answers `mail.campaign_not_released`). **It does not hold back the
   mails already queued at `mail`:** with the versions of `mail` this release was tested with
   (0.13.6), `mail` moves them into its send window by reading the status of the mailing as its own
   carrier, which may not read `massmail:Mailing`, so for the send window the mailing is not
   stopped. They keep going out at the send rate of the mailbox until step 2 cancels them. The rows
   keep their state. The answer is `{mailing, status: "cancelled", handedSeq, more}`; `more` is true
   when the pointer `handedSeq` has moved, so mails may be queued at `mail` (it is true as well when
   every row up to the pointer failed), when the mailing names a generator, which only a further
   `cancel` (or a run of the generator) removes, or when a [task](#tasks) of the module or the part
   of the [preparation](#preparing-a-list-in-portions) hangs at it, which a further `cancel`
   detaches. The first call leaves the task as it is. `more` is true as well when the mailing cannot
   be read again after the write: a further call finds out. A first `cancel` that meets a
   `sendBatch` writing the mailing at the same time fails with `version.changed` or `order.retry`:
   repeat it.
2. **Every further `cancel`** (the mailing is `cancelled`) calls `mail:cancelCampaign {mailbox,
   campaign}` once, in the caller's identity: up to 50 mails of the mailing still queued at `mail`
   become `cancelled`; mails `mail` has taken for sending already can still go out. The answer is
   `{mailing, status: "cancelled", cancelled, more, task?}`; call it again while `more` is true, and
   on `version.changed` or `order.retry` (a mail was reported meanwhile). When `mail` answers `more:
   false`, the call removes the mailing's generator and clears `generator` *(system)*, at the
   version of the mailing read after the call of `mail`. Then, whatever `more` says, it detaches the
   task of the mailing and the part of the preparation, if they hang *(system)*. A mailing that was
   never approved has no mails at `mail`: the call answers `cancelled: 0, more: false` without
   calling `mail`, and detaches the task as well. An error of `mail` is passed on, and the stop of
   step 1 stands.

Who `mail` lets do step 2: the caller needs read on the mailbox and the right to create mails at it
(`mail:importer` or `mail:clerk`), **everyone, the dispatcher included** (else `mail.not_sender`);
and then, **with `mail` 0.15 and later, anyone who may send from the mailbox and read the mailing;
with `mail` before 0.15 only the dispatcher**. `mail` before 0.15 reads the status of the mailing
only as its own carrier, which may not read `massmail:Mailing`, so to it a cancelled mailing does
not count as cancelled, and anyone but the dispatcher, an author included, gets
`mail.not_campaign_dispatcher` (see [known limits](#known-limits)).

While the generator runs, it does step 2 by itself: its next run, at the latest at the next full
minute, is a `sendBatch` at a cancelled mailing, which cancels at `mail` in the same way, once a
minute, until `more` is false, and then removes the generator. A call by hand is faster, and both
may run side by side. Without a generator (`autoSend: false`), or when it rests, step 2 is by hand
only: the dispatcher (with `mail` before 0.15) calls `cancel` again at once. A tenant administrator
may also resume a resting generator, whose next run does step 2 in the dispatcher's identity.

Who may stop: anyone who may write the mailing (`massmail:author`) and the mailing's
`dispatcher`, the person who approved it. The dispatcher holds only read on the mailing with
`massmail:approver`, and a generator runs in that person's name; so the person who hands a
mailing over can always stop it. Step 1 works for both; step 2 as above.

### Rights the approver needs

| Where | Profile | Why |
|---|---|---|
| `massmail` | `massmail:approver` | to approve; the hand-over reads the mailing as `reader`, which `approver` includes; as the dispatcher, also to `cancel` |
| `mail` | read on the mailbox (`mail:mailboxUser`) | the sender address |
| `mail` | `mail:importer` or `mail:clerk` | to create mails at the mailbox (`mail` asks for `create@mail:Mail` beside the mailbox); `approve` checks the right first (`massmail.not_sender`); also for the second step of a stop, which with `mail` before 0.15 only the dispatcher can do |

The generator runs in the approver's identity and needs nothing more. `mail` reads the mailing
and the attachments in the approver's identity. From `mail` 0.13.6 on, the profile may be
assigned without a room; an assignment at the room of the mailbox works as well. (With earlier
versions of `mail` it had to be assigned at the room of the mailbox, else every `sendBatch`
failed with `mail.not_a_mailbox`.)

### What the approval guarantees, and to whom

Towards everyone but the person who approved: after the approval nobody changes recipients or
content, and `sendBatch` hands over only what was approved. The person who approved is the
dispatcher of the campaign at `mail`, and `mail` checks only the mailing's status and dispatcher
at `sendRendered`; that person could call `mail:sendRendered` for the campaign directly with
content of their own, as their profile at `mail` lets them send mails from the mailbox anyway.
That is the boundary of the contract with `mail`, not a way around the approval: it is the person
who approved who acts. Such mails come back as `existing` when they carry the key of a row.

## Tasks

While a person has to act on a mailing, the module attaches a `tasks:Task` of the module `tasks` to
the mailing, and detaches it as soon as the state of the mailing no longer asks for it. Which task
hangs follows from the state of the mailing alone. The calls that change that state compare it with
the task part there and attach, write or detach, as the carrier `system`, within the same call:
`loadRecipients`, `prepare`, `stepPrepare` (when the phase or the error state changes, and in every
portion while a task of the module hangs), `failPrepare`, `approve`, `sendBatch`, every further
`cancel`, `acknowledge` and the hook `noteChange`; and the [hourly check](#the-hourly-check-watch)
brings in step what none of them did. Their answer names what happened in `task`: `attached`,
`updated`, `detached`, `replaced` (another role), `foreign`, `blocked` or `denied` (see below);
nothing when there was nothing to do. A task is a notice, never a condition: no operation checks
whether one hangs.

The first row that applies counts; "draft" includes `rendering`, and "every row checked" means
`rows > 0`, `loaded = rows`, `checkedSeq = rows`, `renderedHash` set and `checkFailed` set.

| Task | Mailing | `role` | `assignees` | `subject` |
|---|---|---|---|---|
| none | `cancelled` | | | |
| `prepare_failed` | draft, the part `massmail:Preparing` in its error state (`prepareStatus: failed`) | `massmail:author` | the author (`createdBy`) | `prepare_failed · <error_id>` |
| `prepare_stalled` | draft, the part without a portion for 60 minutes (`prepareSince`) | `massmail:author` | the author | `prepare_stalled · <prepareSince>` (UTC) |
| none | draft with the part, being worked through | | | |
| `check_needed` | draft, every row loaded, `renderedHash` empty (never checked, or changed since: see [`noteChange`](#hooks); for a list never checked see [known limits](#known-limits)) | `massmail:author` | the author (`createdBy`) | `check_needed` |
| `rows_failed` | draft, every row checked, `checkFailed > 0` | `massmail:author` | the author | `rows_failed · <checkFailed>/<rows>` |
| `approve` | draft, every row checked, `checkFailed` 0 | `massmail:approver` | none | `approve · <rows>`, with `fourEyes` `approve · <rows> · four-eyes` |
| `handover_stopped` | `approved`, `handRestingSince` set (by the [hourly check](#the-hourly-check-watch)) | `massmail:approver` | the `dispatcher` | `handover_stopped · <handRestingSince>` (UTC) |
| `rows_not_handed` | `approved`, `handedSeq = rows`, `failedRows > 0`, `failedAckAt` empty | `massmail:approver` | the `dispatcher` | `rows_not_handed · <failedRows>/<rows>` |
| none | anything else, also a draft whose list is not loaded completely | | | |

- **The subject** is always `<state> · <detail>` (the state alone when it has no detail), at most
  200 characters: the key of the state and a number, a time or a code. It names nothing of the
  mailing's content (no name, no mail subject, no address, no value of the list); whoever may read
  tasks reads it, also without the right to read the mailing.
- **What the module writes.** On attaching: `subject`, `status: "open"`, `role`, `origin:
  "massmail"`, every other attribute named empty, and the links of `assignees`. While the task
  stays: `subject`, `status: "open"` again if it was closed, `assignees`; never `role`. A change
  of role (for example `approve` after `check_needed`) detaches the old task and attaches the new
  one in one write. Before detaching it unlinks `assignees`, `escalateTo`, `concerns` and
  `editor`.
- **One write from a fresh read, in the caller's order.** The module reads the mailing as the
  carrier right before it writes the task and writes at that version (`expectVersions`). A write
  that loses against another call fails with `version.changed`, or with `order.retry` on kernel
  0.12.8. The operation and its task run in one order of the kernel, so a lost race rolls back the
  whole call, a hand-over to `mail:sendRendered` included: nothing is written, and the call is
  repeated (see the rules for the caller of each operation). The same holds for a save of an
  author that runs `noteChange`: when the hook's write loses a race (`version.changed`,
  `order.retry`, or `lock.held` while someone holds the mailing), the save is undone; repeat it.
  The hourly check is the exception: it writes without `expectVersions` (see below).
- **What it leaves.** A task part with another role, or none, is someone else's: the module never
  writes it and attaches none beside it (`foreign`). A part with the module's role and a `parent`,
  subtasks or a `recurrence` is left (`blocked`). A write the carrier may not make, such as at a
  mailing outside the room `massmail`, is skipped (`denied`). None of these fails the operation.
- **Working on a task.** Holders of `author` and `approver` may write the task (status
  `in_progress` or `waiting`, notes); `tasks` refuses `done` and `cancelled` for a task with a
  role (`tasks.status_reserved`). The hook `checkMailing` passes values under `tasks:Task`, also
  at an approved mailing. Accounts someone links to `assignees` by hand do not stay: the next time
  the module brings the task in step it sets `assignees` to the accounts of the table (none for
  `approve`).
- **How a task ends.** Each task ends when its cause is gone, at the next call that brings the
  task in step:
  - `prepare_failed`: with `prepare` after a correction, which takes the preparation up again, or
    with a new mailing;
  - `prepare_stalled`: with the next portion of the preparation;
  - `check_needed`: with the check of the mailing (`prepare`, and its portions), which leads to
    `rows_failed` or `approve`;
  - `rows_failed`: with a new check after a change of the template, the letterhead or the files (a
    change of a template or recipient attribute, the mailbox or the letterhead link runs
    `noteChange`, which gives `check_needed`, and the check then ends without failed rows; a change
    of the letterhead's own values or of an asset runs no hook: `prepare` asks for the new check,
    whose first portion starts over, as the fingerprint changed); it never ends with an approval,
    which `approve` refuses while rows failed;
  - `approve`: with the approval (`approve`), or with a change of the draft (`check_needed`);
  - `handover_stopped`: when the generator runs again (`sendBatch` with `resume: true`, or resumed
    by a tenant administrator) or is gone; a `sendBatch` that moves the pointer empties
    `handRestingSince` and detaches the task at once, otherwise the hourly check does within an
    hour;
  - `rows_not_handed`: with `acknowledge`;
  - every task: with a further `cancel`.

  A mailing checked before `checkFailed` existed gets no task until its check ends anew.

### The hourly check (`watch`)

The module's one schedule, `watch`, runs every hour as the carrier `system` (rule `FREQ=HOURLY`;
the kernel runs it, nobody calls it). It handles what no call of a person changes:

| Finding | Write *(system)* |
|---|---|
| approved, the generator rests (as the kernel lists the generators to the carrier, those running in an approver's identity included), `handRestingSince` empty | `handRestingSince` set to now, and the task `handover_stopped` attached to the `dispatcher` |
| approved, `handRestingSince` set, the generator runs again or is gone | `handRestingSince` emptied, the task detached |
| the task of the mailing is not the one its state wants | the task brought in step |
| a draft whose preparation had no portion for 60 minutes | the task `prepare_stalled` attached to the author |
| a cancelled mailing with the part of the preparation | the part detached, with the task in step |

**Which mailings.** The candidates are the mailings of the filters `handingOver` (approved, with a
generator), `ownTasks` (carrying a task of the module), `taskDue` and `preparing` (carrying the
part of the preparation), read in pages of 500 to the end of each list, ordered by id, each once.
A draft whose preparation is not in its error state and whose `prepareSince` is younger than 60
minutes is passed over: the drone is
working on it, and a write under its lock would fail the run.

**Sections and budget.** One run visits the candidates in sections of 10. It starts at a point that
moves by 10 from run to run: the number of a run is its scheduled time (`scheduled`, which the
kernel adds) in seconds since 1970 divided by 3600, and the run starts at the candidate with the
index (number × 10) modulo the number of candidates, going round from there. Nothing is stored
between runs. The first section always runs; no section starts after 4 s since the start of the
run, and no mailing is visited or written after 7 s; the order of a run has 10 s. While the list of
candidates stays the same, every candidate is in the first section of a run within ⌈candidates /
10⌉ runs, so within that many hours, even when no run gets past its first section.

**Writes.** Each candidate is read afresh as the carrier and written at most once, only where
something changes, in one order with its task, **without `expectVersions`**: a `version.changed`
would discard the whole run (see below). A write on a state that changed meanwhile is set right by
the next call that brings the task in step. A write that attaches a task is the exception: it
expects the version it read. The kernel refuses a second attach of a task with
`type.already_attached`, which would count as a failure of the schedule; at the version read, an
operation that attached the task in between makes the run fail with `version.changed`, which
passes, and the next run finds the task in step. A candidate the run cannot read (but for a passing
conflict, see below) or that the carrier may not write is left out and counted in `skipped`: a
single such mailing would otherwise fail every run and let the schedule rest. The answer is
`{candidates, visited, written, skipped, left}`; `left` counts the candidates not visited.

**One run is one order.** The kernel gives a schedule no sections of their own: a write of the run
that fails (a lock someone holds on the mailing; an attach at the same moment as an operation's)
discards everything the run wrote, for other mailings too, and the kernel answers the run with the
first error of that write, whether the module catches it or not. A lock held by a person or by the
drone (`lock.held`) thus ends the run as well, without counting. The run passes errors on
unchanged. A schedule is a generator of the module at the kernel: `lock.held`, `lock.expired`,
`version.changed`, `order.retry` and `tenant.busy` count as passing conflicts, the kernel runs the
occurrence again while it is due and does not count it toward the three failures after which a
generator rests; any other error counts (see [known limits](#known-limits)).

Module code cannot read the locks of an object, so the run does not leave out a mailing someone
holds locked.

**Where tasks are attached.** The module is built to attach a task in the operation that changes
the state, as the carrier. The code can be switched (`ATTACH_IN_ORDER` in `ops/logic/src/task.rs`)
so that operations only write `taskDue` with the state wanted and `watch` attaches the task; the
declared rule of the schedule is then `FREQ=MINUTELY;INTERVAL=10`, and the number of a run counts
in 600 s. In that setting a task appears up to 10 minutes after its cause.

## Hooks

| Type | On | Operation |
|---|---|---|
| `massmail:Mailing` | create, update, delete (also detach of the type); link and unlink of `mailbox` and `letterhead` | `checkMailing` (before) |
| `massmail:Mailing` | update; link and unlink of `mailbox` and `letterhead` | `noteChange` (after) |
| `massmail:Delivery` | create, update, delete (also attach and detach of the type); link and unlink of `mailing` | `checkRow` (before) |
| `massmail:Approval` | update, delete | `checkApproval` (before) |
| `massmail:Approval` | create (also attach of the type) | `checkApproval` (commit) |
| `massmail:Preparing` | create, update, delete (also attach and detach of the type) | `checkPreparing` (before) |

`checkMailing` lets the carrier `system` through. For everyone else: a new mailing (also the
mailing's type attached to an object that is no mailing yet) is a `draft` and must name the caller
in `createdBy`; a type attached to an object that is a mailing already (a subtype of the mailing),
which the kernel runs as a create, is a change of that mailing and follows the rules of an update
below; the state attributes (`status`, `createdBy`, `renderedHash`, `checkedSeq`, `approvedBy`,
`approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`, `loaded`,
`listOptions`, `handedSeq`, `handedAt`, `generator`, `checkFailed`, `failedRows`, `failedAckAt`,
`handRestingSince`, `taskDue`) cannot be written; `fourEyes` cannot be switched off; an approved or
cancelled mailing, its mailbox and its letterhead cannot change (`massmail.mailing_fixed`); a
mailing that names a generator is not deleted and its type not detached (`massmail.mailing_fixed`),
as only the module can remove the generator; `maxMailSizeKb` stays within 1 to 2048 on every write
(`massmail.bad_params`), and so do `fromName` and `replyTo` within the rule of `mail`; while the
list is being loaded, `toColumns`, `ccColumns`, `bccColumns`, `skipColumn` and `attachmentColumn`
cannot change (`massmail.loading`). The kernel files a value under the type that defines the
attribute, also when an operation gives it under the key of a subtype or another type of the object;
so the hook reads the values under every type key of the operation (and those of an `attach`), and
an attribute of the mailing under another key counts as one of the mailing, with one exception:
values under `tasks:Task` are the task's, which defines `status` and `subject` itself, and the hook
passes them in both forms (`types` of an update, `values` of an attach). The module does not see the
catalog and cannot tell a subtype of the mailing from another type of the object: an object that is
a mailing should carry no other type with attributes named like the mailing's (`name`, `status`,
`subject`, `rows`, …), whose changes the hook would refuse as changes of the mailing.

`noteChange` runs after a write of a mailing and lets the carrier `system` through, so the
module's own writes never call it into action. When anyone else changes a template or recipient
attribute (every attribute `createMailing` takes but `name` and `fourEyes`), the mailbox or the
letterhead of a draft whose `renderedHash` is set, it empties `renderedHash` (a mailing in
`rendering` becomes `draft`) and brings the [task](#tasks) in step, in one write of the carrier at
the version it read right before: the task `approve` gives way to `check_needed` for the author,
and `approve` refuses until the mails are checked again. A switch of `fourEyes` alone only brings
the task in step (its subject). Values under `tasks:Task` are not the mailing's and pass, as in
`checkMailing`. It reads the state first and writes at most once per order. It checks nothing
again itself and attaches no part of the preparation; `prepare` asks for the new check.

`checkRow` lets the carrier `system` through and refuses everyone else, in every state of the
mailing (`massmail.module_only`), also when someone links a row to another mailing or unlinks it. A
row is a part of its mailing, and on kernel 0.12 the rights on the mailing reach its rows; without
the hook an author could change, delete or add rows. Rows are created by the preparation
(`loadRecipients` on its short way, `stepPrepare`), checked by it and by `prepare`, and written by
`sendBatch`; none is deleted on its own. Rows deleted together with their mailing run no hooks, so
deleting a mailing deletes its rows. See [who writes what](../architecture.md#who-writes-what).

`checkApproval` keeps the approvals the module's. Changing or deleting one is refused to everyone
but the carrier (`massmail.module_only`). An approval is created by `approve` in the approver's
identity, so its creator tells nothing; instead the hook runs at the end of the order that creates
it and reads, as the carrier, the mailing it names (`mailingId`): the mailing must be `approved`
by the account of the order, with `approvedAt` equal to the approval's `at` and `renderedHash`
equal to its `fingerprint`, the approval must refer to that mailing, and it must be the mailing's
only approval. Only the module writes that state of a mailing, so an approval created any other
way fails: before `approve` the mailing is not approved, after it there is one already.

`checkPreparing` keeps the part of the preparation the module's. It lets the carrier through and
refuses everyone else (`massmail.module_only`), the drone's account included, when an order
attaches the part (or creates an object with it), writes values under `massmail:Preparing`, or
detaches it. An update of the mailing runs the hooks of every type of the object; one without
values under `massmail:Preparing` passes, and so does deleting the whole mailing. `checkMailing`
and `noteChange` pass values under `massmail:Preparing`, which are not the mailing's.

None of the hooks can be called as an operation (`hookOnly`).

### Known limits

- **Tasks in the lists of `tasks`.** A task of a mailing shows in the task views without an action;
  closing it there is refused (`tasks.status_reserved`). It ends when its cause is gone, at the
  next call of the module that changes the state of the mailing, or at the hourly check (see
  [tasks](#tasks)).
- **What no call of the module sees.** A change of an asset, of the letterhead's own values or of
  the mailbox's sender address reaches no hook: the task `approve` stays until the preparation
  runs again (`prepare`, whose first portion starts over), and `approve` refuses meanwhile with
  `massmail.changed`, its hint naming `prepare`.
- **A resting generator is noticed late.** Only the [hourly check](#the-hourly-check-watch) sees
  it: the task `handover_stopped` appears up to an hour after the generator came to rest, later
  when there are more candidates than a run visits; `progress` shows the generator's state at
  once.
- **The hourly check is one order.** A write of a run that fails discards the whole run. A mailing
  whose write fails lastingly (for example, held under a person's lock) discards every run that
  reaches it, and so holds back the tasks of other mailings that only the check sets, until the
  lock ends or a call brings that mailing's task in step. With few candidates every run reaches
  it. A run that fails otherwise than by a passing conflict counts as a failure of the schedule;
  after three in a row the kernel lets the schedule rest until a tenant administrator resumes it
  ([the hourly check](../tenant-admin/README.md#the-approval), for tenant administrators). A
  mailing the run cannot read or may not write is left out (`skipped`); a single mailing whose
  write the kernel refuses lastingly for another reason still lets the schedule rest.
- **Locked mailings.** Module code cannot read the locks of an object, so the check cannot leave a
  locked mailing out.
- **A changing number of candidates.** The start of a run moves by 10 among the candidates as they
  are at that run; while their number changes from run to run, that every candidate is reached
  within ⌈candidates / 10⌉ runs is not guaranteed.
- **The hourly check writes without a version check, but for an attach.** A run that attaches a
  task at the same moment as an operation fails with `version.changed`: nothing of the run stays,
  and the kernel runs it again; a task is never attached twice. Its other writes may land on a
  state that changed meanwhile; the next call that brings the task in step sets it right. A write
  of the run may make a concurrent run of a generator fail once with `version.changed` or
  `order.retry`, which the generator repeats.
- **A preparation nobody works through** stands still until the hourly check gives the author
  `prepare_stalled`, up to two hours after the last portion; `progress` shows it at once
  (`prepare.state` `working` with an old `since`).
- **At most 2000 rows.** A longer list is taken in and ends in the error state
  `massmail.too_many_rows`; split it into several mailings.
- **No values of the list in an error.** `prepareError` names line numbers and column names only,
  never an address or a cell: whoever holds `massmail:reader` reads the part, and its code goes
  into the subject of a task. The rows themselves show the rest to whoever may read them.
- **Errors of the template, the sender or the assets take three tries.** They are no error of the
  list: a portion fails with them, the drone reports it, and only after three tries, about three
  minutes, does the error state `prepare_failed` name them. A person calling `stepPrepare` by
  hand gets the error at once.
- **A changed list after the first rows.** When the content of the mailing changes while its rows
  are being created (phase `load`), the preparation ends in `massmail.changed`; a new list is
  refused once rows exist (`massmail.already_loaded`), so only a new mailing helps.
- **One task part per mailing.** A task someone else attached to a mailing (another role, or none)
  keeps the module from attaching its own.
- **Outside the module's room.** A mailing in a room outside `massmail` gets no task: the module's
  rights at `tasks:Task` hold in that room only.

Some operations of the kernel on a mailing run none of these hooks, or run only the check on
delete. None of them lets anything that was not approved reach a recipient; each either fails
closed or changes nothing the mails are built from:

- **Detaching `massmail:Mailing`.** It runs the hook on delete: refused while the mailing names a
  generator. Otherwise the object is no mailing any more: `sendBatch` hands nothing
  more over and `mail` no longer finds an approved mailing for the campaign. Attaching the type
  again makes a new draft under the rules of a create, but the rows of the old mailing stay
  linked to the object: once a list is loaded again, its rows are no longer numbered each once,
  and `approve` refuses. Create a new mailing instead.
- **`move`, `place` and `remove`.** They change the rooms a mailing lies in, and with them who may
  read or write it; they write no value and run no hook, also when `remove` takes the mailing out
  of its last room. A mailing the person who approved can no longer read is
  not handed over until that is undone.
- **`content`.** The content of a mailing is its stored list. Replacing it while the list is being
  prepared ends the preparation in its error state (`massmail.changed`, against `listSha256`);
  once the rows are loaded the content is not read again: the mails are built from the rows, which are
  fixed and part of the approval.
- **The second step of a stop, with `mail` before 0.15.** `mail:cancelCampaign` accepts a caller who is
  not the mailing's dispatcher only when the mailing is cancelled, and `mail` before 0.15 reads that
  status as its own carrier, which may not read `massmail:Mailing`. So with `mail` before 0.15 only the
  dispatcher (by hand, or through the generator running in that identity) cancels the mails
  queued at `mail`; anyone else gets `mail.not_campaign_dispatcher`. `mail` 0.15 and later read
  the status in the caller's identity first, so anyone who may send from the mailbox and read the
  mailing can do it. When the generator rests and nobody who may do step 2 acts (with `mail` before 0.15:
  the dispatcher's account is deactivated, or the person does not act), the generator stays named
  and the mailing cannot be deleted. Nothing is handed over meanwhile.
- **The first step does not hold queued mails back.** With the versions of `mail` this release was
  tested with (0.13.6), the send window of `mail` reads the status of the mailing as the carrier of
  `mail`, which may not read `massmail:Mailing`; so mails already queued keep moving into the send
  window and going out at the send rate of the mailbox after the first `cancel`, until step 2
  cancels them. Call `cancel` again at once; the generator does it at its next run.
- **A stop that cannot reach `mail` at all.** If `mail:cancelCampaign` fails lastingly for
  everyone who may do step 2 (most often: the right to create mails at the mailbox is gone), no
  call gets `more: false`, with the same effect, and the queued mails keep going out. The way out
  is that right; then a further `cancel`, or a run of the resumed generator, cancels the mails
  and removes the generator.

## Filters

| Filter | Type | Selects |
|---|---|---|
| `renderFailed` | `massmail:Delivery` | Rows whose mail could not be checked |
| `handFailed` | `massmail:Delivery` | Rows `mail` refused at the hand-over (`error` says why) |
| `ownTasks` | `tasks:Task` | Tasks with a role of this module (`massmail:approver`, `massmail:author`): the tasks it attached to mailings |
| `handingOver` | `massmail:Mailing` | Approved mailings with a generator |
| `taskDue` | `massmail:Mailing` | Mailings whose task `watch` is to attach (only while operations do not attach tasks themselves) |
| `needsPrepare` | `massmail:Preparing` | Preparations not in their error state and with fewer than 3 tries: the drone is woken by them |
| `readyToPrepare` | `massmail:Preparing` | Of these, those not waiting for a retry (`prepareRetryAfter` empty or past): the drone locks from them |
| `preparing` | `massmail:Preparing` | Every preparation, also in its error state: one of the lists of `watch` |

## Errors

Every error is JSON with `error_id`, `description`, `params` and a `hint` that names the next step.

| HTTP | Codes |
|---|---|
| 400 | `massmail.bad_params` (a parameter is missing or wrong; `params.param` names it), `massmail.unknown_operation` (no operation of that name, the hint lists them; also `renderBatch`, gone since 0.3.0, whose hint names `prepare` and `stepPrepare`) |
| 404 | `massmail.not_a_mailing` (also: `stepPrepare` and `failPrepare` at an object that is no mailing), `massmail.not_readable`, `massmail.no_line`, `massmail.not_dispatcher` (`sendBatch` by an account that is not the mailing's `dispatcher`) |
| 409 | `massmail.not_draft`, `massmail.already_loaded` (`loadRecipients` at a mailing whose rows are created), `massmail.changed` (also: rows, the parts of a row or the sender address differ from what was approved), `massmail.count_mismatch`, `massmail.not_approvable`, `massmail.four_eyes`, `massmail.no_rows` (also: `prepare` without a list taken in), `massmail.render_failed_rows`, `massmail.mailing_fixed` (also: deleting a mailing that names a generator), `massmail.loading` (the list is not loaded completely or is being prepared, or a column it depends on is changed while loading), `massmail.module_only` (someone but the module creates, changes or deletes a row, changes or deletes an approval, or creates one that does not fit its mailing; attaches, writes or detaches `massmail:Preparing`; anyone but the module runs `watch`), `massmail.not_approved` (`sendBatch` on a mailing that is not approved or has no single approval of its fingerprint), `massmail.not_sender` (`approve` by a person who may not create mails at the mailbox: `mail:importer` or `mail:clerk`), `massmail.human_required` (only a person approves), `massmail.not_preparing` (`stepPrepare` or `failPrepare` at a mailing without the part of the preparation, or with the part in its error state) |
| 422 | `massmail.bad_template`, `massmail.render_failed` (also: a row, the template or the assets can no longer be built at the hand-over), `massmail.too_large`, `massmail.too_many_parts` (more than 500 assets, or more than 8 MiB of assets), `massmail.no_sender`, `massmail.bad_address`, `massmail.no_recipient`, `massmail.bad_answer` (the answer of `mail` does not fit the request, or `approve` got a generator without an id from the kernel); recorded only in `prepareError` (and `prepare.error`), never a refusal: `massmail.bad_list`, `massmail.bad_rows`, `massmail.missing_columns`, `massmail.too_many_rows`, `massmail.list_too_large`, `massmail.unknown` (an `errorId` given to `failPrepare` outside the pattern), `massmail.changed` and `massmail.no_rows` as final errors of the list |

The kernel passes on only these four statuses from module code; every error of the module has
one of them.

`massmail.not_rendered` is declared with its status and not raised. A refused right is the kernel's
`rights.denied`. Errors of the kernel and of `mail` are passed on unchanged, among them
`module.timeout` (the call ran longer than 10 seconds and wrote nothing), `module.content_too_large`
(a list or asset above 16 MiB), `mail.not_sender` (the caller lost the right to create mails at the
mailbox, also at a further `cancel`), `mail.campaign_not_released` (the mailing is not approved
(also: cancelled), does not name the caller as dispatcher, or cannot be read) and
`mail.not_campaign_dispatcher` (cancelling at `mail` by someone who is not the dispatcher; with
`mail` before 0.15 also after the stop, see [known limits](#known-limits)). Errors of the kernel's
generators (`generator.…`) pass unchanged as well. `massmail.bad_answer` also names an answer of
`mail:cancelCampaign` without `cancelled` and `more`, and, at `approve`, a generator the kernel
created without an id (the approval is then not written).

## Breaking changes against 0.2.0

This state of the module is `0.3.0`. A client, a drone or a tenant written against `0.2.0` breaks
at these points; the first five matter most. [CHANGELOG.md](../../CHANGELOG.md) lists them as well.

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
11. `requires` names `tasks`. Kernel 0.12.8 and `tasks` 0.7.0-alpha.11 or later are required.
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

`0.1.0` was the version with its own sending queue. A client or drone written against `0.1.0`
broke at these points with `0.2.0`; points 4 and 5 are overtaken by 0.3.0 (see above).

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
