# Changelog

## 0.5.0 (unreleased)

Written for a kernel that protects referenced objects: it deletes nothing a live reference from
outside points to (`object.referenced`), references from frozen objects excepted, and a clone's
link `clonedFrom` to its source counts like any reference. The module asks before it deletes, by a
question to the kernel as its carrier (the host function `blockers` of WIT `i3cm:module@0.13.0`,
which only reads and never aborts the order: what would hold these objects if they were deleted
now). Requires kernel 0.13.0-beta.1 or later (`minKernel`); the component is built against the
WIT of that kernel, and the kernel feature `blockers` (`kernelFeatures`). Requires the version of `mail` for kernel 0.13.0-beta.1:
the one whose `deleteCampaign` unlinks the campaign from the mails left before it deletes the
campaign (an older `mail` leaves cancelled mails pointing to it, and the kernel then refuses to
delete the campaign). Requires `tasks` 0.8.0-alpha.1 or later (tested with 0.8.0-alpha.2;
with 0.7 the last portion of a preparation by the drone fails). Nothing of existing data is
changed.

Objects of the module are cloned as the kernel 0.13.0-beta.1 clones (`{"op": "clone"}`, with the
decorators `@noClone` and `@notClonable`): a clone of a mailing is a draft, see below. Cloning a
mailing that carries the module's task needs `tasks` 0.8.0-alpha.4 or later (it marks
`tasks:Task` `@noClone`, so the clone has no task); with an older `tasks` such a clone is refused
(`rights.denied` or `tasks.role_reserved`).

### Changed

- **A portion of the preparation also ends after 4 seconds.** Besides 25 rows and 8 MiB, a
  portion starts no further row once 4 seconds have passed since the call began (at least one row
  per portion), and a list prepared within `acceptList` leaves the rest to the drone then: the
  kernel bounds the whole order in time, and a portion of 25 slow mails could run past it.
- **The check of one mail or row per line costs the same at every size.** At the end of an order
  that records mails or rows, the hook `checkDeliveries` looks up only the lines of that order
  (a query for those lines), not every mail and row of the mailing; the count of mails and rows is
  taken once, when the mailing is marked prepared (and at `skip` and `unskip`). A list of more than
  500 rows is marked prepared in a call of `stepPrepare` of its own after the last portion of
  rows (that portion answers `more: true` with all rows done). Before, every portion read all mails
  and rows made so far, and late portions of a long list ran out of time.
- **The steps that write per mail stop in time.** `stepHandOver`, `stepDiscard` (its mails and
  rows) and `stepCancel` write one order per mail and start no further one once 3 seconds have
  passed since the call began (at least one per call), answering `more: true` while work is left
  (the first of those orders holds the mailing at the version the step read, and the closing
  order names it again, so a write committed in between refuses the step);
  `stepDiscard` calls `mail` per mailbox likewise. Every write at `mail` runs `mail`'s hooks, and a
  hand-over of 50 mails in one call ran past the kernel's 10 seconds. `watch` starts new work for
  4 seconds (6 before), and the upgrade's settling of one mailing stops its calls of `mail` after
  3 seconds and waits for the next run.
- **Ending deletes the mails never handed over.** After the campaign is cancelled, `stepCancel`
  deletes the mails that were prepared but never got the order to send (a mailing ended before or
  during its hand-over), in portions, so that the campaign can go at `mail`; a mail a live
  reference holds is left. `Stopping` gets `unsent` (the number deleted, counted in the close's
  `mails`) and `after`, both written by the module only; `stepCancel` answers `unsent`. `watch`
  ends such a mailing the same way when its campaign is gone at `mail`. Before, the mailing closed
  and its prepared mails kept the campaign open.
- **Discarding deletes nothing that a live reference from outside points to.** `discard` asks
  for everything it would delete (the mails of the campaign that are neither frozen nor sent, the
  rows without a mail, and with `then: "delete"` the mailing); `stepDiscard` asks again in its
  first step, for every portion of mails, and for the mailing before its campaign is deleted.
  With references in the way nothing is written: `discard` and the step answer
  `massmail.referenced` (409) with `blockers` (`{object, type, field, target}`, at most 100), `total`
  (the number named) and `moreHidden`. `discard` names only references the caller may read; a
  clone's reference carries `clone: true` and `mayUnlink`. A step names none (its error stays at
  the mailing for everyone who reads it): `moreHidden` only. An object the kernel no longer finds
  is left out; a refusal about something the carrier cannot read counts as hidden references. The module never unlinks a reference of another module
  or the origin of a clone; it is resolved there, and then tried again. A reference made between
  the question and the delete is refused by the kernel at the end of the order, and the step is
  undone; the kernel's own error then (`object.referenced`) names the holders as the carrier sees
  them, and for a step of the drone it may reach the failure kept at the mailing.
- **`discard` takes `probe: true`**: it writes nothing and answers `{mailing, probe: true,
  allowed, blockers, total, moreHidden}`; also at a mailing of an older version left waiting
  (with `state: "upgrade_pending"`, for its rows and the mails that never went out).
- **`discard` asks about a sample.** `discard` and its first step ask about the first 100 mails
  (then rows) they would delete, and the mailing, not about all of them; the probe says
  `more: true` when there is more. The steps ask about every portion before they delete it, so a
  reference beyond the sample stops discarding there. Before, a mailing with 5000 mails could not
  be discarded or probed in time.
- **What holds is named to whoever reads it.** When something is in the way, the module asks
  `blockers` once more in the caller's identity and names what the caller reads, also a holder
  the carrier does not read (a person's task in a room of another module). `mayUnlink` at a
  clone's reference is true when the caller may write one type of the clone (ending the link
  needs no more).
- **The upgrade from an older version is not held up by a reference.** A draft of an older
  version whose rows, or mails that never went out, a live reference from outside points to
  waits (reason `referenced`, or `error:<error id>` when the kernel would not delete a row for
  another reason) and nothing of it is deleted; the upgrade goes on with the others.
- **A clone of a mailing is a draft.** It takes over the template and the settings, the
  mailbox, the letterhead and the assets; not the list, the state, the link to an approval, the
  rows or the attributes of an older version. Lists, the progress object, approvals and mails
  carrying `massmail:Recipient` cannot be cloned (`object.no_clone` when cloned themselves; such a
  mail is left out as a part of another object's clone). The cloned assets belong to the clone:
  `ownerId` is not taken over, and the new hook `onAssetCloned` sets it to the mailing or
  letterhead the asset hangs at (the carrier gets `write` on `massmail:Asset` for it); the
  module counts an asset only when it also hangs at its owner (a mailing prepared before with an
  asset that names it but does not hang at it reads as changed and is prepared again). A mailing
  that carries content (such as the list of an older version) is not cloned; clone a mailing into
  the room `massmail` (`sameRoomsAs` of the source). Should a clone carry a type of the state or an
  attribute of an older version all the same (also as values given with the clone), the create
  hook (with `clonedFrom`) refuses it (`massmail.module_only`), also for the carrier; so does the
  hook of `massmail:Recipient` for a clone of a mail.
- **Lists go only when nothing else points to them.** When a list is replaced (by `acceptList`
  or linked directly) every other list taken in for the mailing is deleted, and when a mailing is deleted
  its lists and progress object go with it, each only when the kernel says nothing else live points
  to it; one still pointed to stays, and that is no error. Before, only other mailings were
  looked at.
- **An approval does not hold its deleted mailing.** When a mailing is deleted, an approval of it
  that is not frozen loses its link `mailing` (hook `onDeleted`) and stays as a record with
  `mailingId`.

## 0.4.1 (2026-12-25)

Tested with kernel 0.13.0-alpha.4, `dms` 0.7.0-alpha.13, `mail` 0.16.2-alpha.1 and `tasks`
0.8.0-alpha.2 (install `tasks` before `dms`).

Requires `mail` 0.16.1 or later (first as the pre-release `v0.16.1-alpha.1`): its `deleteCampaign`
with `probe: true` reports missing rights as data (`allowed: false`, `reason`, `mailing`,
`mailbox`, perhaps `hint`; no counters and no `deletable` then, so `allowed` is read first).
Bad parameters and errors of the host or the kernel still fail the call. With an older `mail`, the probe `watch` now makes (new in
this version) fails for a mailbox the carrier has no rights for, and with it the whole run.

### Fixed

- **A campaign cancelled or deleted at `mail` past the module** no longer leaves the mailing
  `sending` (or `stopped`) for good. The schedule `watch` reads the campaign of every sending or
  stopped mailing: when it is cancelled or gone, the mailing ends as if stopped with `final`
  (`Stopping` with `final` while mails still carry the order, and the operations drone withdraws
  them; otherwise it is closed at once). Nothing more is sent. `watch` answers `ended` as well.
- **`watch` never ends a mailing on a campaign it merely does not find.** The carrier's read of a
  campaign comes back empty also where its rights do not reach (a private mailbox's room); a
  campaign not found is confirmed with `mail` itself (`mail:deleteCampaign` with `probe: true`,
  `campaign: null`), after the other work of a run and only
  in a run that wrote nothing else (a failing call aborts the whole order), with at most three
  calls per run. Unconfirmed, the mailing stays as it is; `watch` counts it in `unconfirmed`. A failing
  read of a campaign decides nothing. A mailing with no mail at `mail` is never ended for want of
  a campaign.
- **Every missing campaign is confirmed in time.** The list of mailings to confirm starts three
  places further on every hour, so mailings that are never confirmed no longer keep a deleted
  campaign behind them from being asked. `watch` does not check the rights for the probe itself
  (it cannot see them as `mail` does); it checks only that the call is well formed and leaves
  the rights to `mail`: an answer `allowed: false` leaves the mailing as it is (`unconfirmed`)
  and, like every probe, counts against the three per run. An answer without `allowed` is taken
  as before. `discard` fails its step on an answer whose `allowed` is not `true` (`false`, or not
  a boolean), as it did on the refused call, and releases or deletes nothing. The upgrade of old
  mailings no longer discards the whole run on it: the mailing waits with `upgradeWaiting:
  "error:<reason>"`, nothing more is deleted for it, and it is tried again in its turn. Documented limit: a run that writes anything else asks nothing, so an installation whose
  `watch` writes in every run never confirms.
- **The reason of a close follows from the mails alone:** `ended` when a mail was withdrawn (or a
  hand-over stopped half-way left mails without the order), else `sent`, the same for a cancelled
  and a deleted campaign, sending or stopped. A campaign cancelled after all its mails went out
  closes the mailing as `sent`.
- **Deleting an object that carries a task no longer fails.** With `tasks` 0.8, every object with
  an open task carries the marker `tasks:Open`, and the kernel asks `delete` on it as well; the
  carrier holds no rights on it, so the last step of `discard` with `then: "delete"` failed for
  a mailing that still carried a task (the module's own not yet taken off, or one without a
  role), and so did deleting its list and progress object. The module now unlinks every end of
  the task and detaches it in the same order, before the `delete`; `tasks` takes the marker off
  itself. The same holds for a list replaced by a new one, a row deleted by `discard` or
  `unskip` and the rows of an older version deleted by the upgrade. The task's ends unlinked now
  include `parent`, `series` and `current` as well, and every unlink names its reference
  (`tasks:Task.<end>`). The profiles stay as they were (no rights on `tasks:Open`). Not covered,
  and documented: a task with the role of another module (only that module detaches it), a task
  with a deadline (`tasks:Deadline` stays behind), and an unsent mail carrying an open task; the
  delete still fails for those.

- **The hourly check `watch` no longer fails once a mailing is confirmed closed.** The kernel
  asks `freeze` on every type an object carries itself, and a closed mailing still carries
  `massmail:Prepared`, `massmail:Approved` and `massmail:Closed`, on which the carrier's profile
  `keeper` gave no `freeze`: every run after the first `confirmClose` was refused as a whole. The
  profile now gives `freeze` on these three types in the module's room (beside
  `massmail:Mailing` and `massmail:RecipientList`), which also lets the upgrade freeze the
  finished mailings of an older version it closes. Before it freezes a mailing, `watch` now asks
  the kernel whether the carrier may freeze the whole mailing (`may` with `freeze`, which the
  kernel answers with the rights and the never-frozen types as the freeze checks them: no block, nothing that is never frozen on it or its
  parts, and `freeze` on every type it carries, also one the carrier cannot read). A mailing the
  kernel says no for is counted in `unfreezable` and asked again in the next run; the others go
  on. `watch` no longer reads the filter `freezable` for this.

### Changed

- The carrier's profile `keeper` no longer writes `dms:Document` and `mail:MailAttachment`; it
  keeps read, create and delete on them.
- The documentation tells that an account that may create `mail:SendOrder` can order single
  mails of an approved or stopped mailing outside the hand-over, and that the count of the
  hand-over then lags behind.

### Tests

- The test double of the kernel asks `freeze` on every type of an object it freezes, and gives
  the carrier `freeze` only on the types the profile `keeper` names; `may` with `freeze` answers
  for the whole object as the kernel does, and types can be hidden from every view. New tests: the carrier may
  freeze every type a closed mailing carries; a mailing with a type the carrier may not freeze,
  also one it cannot read, is skipped and the others are frozen; the upgrade freezes a finished mailing of an older
  version; the list is frozen at the approval.
- The test double of the kernel keeps the marker `tasks:Open` as `tasks` does (attached while a
  task is open or has a role, taken off with the task, `tasks:Escalation` too), gives the carrier
  no rights on either, refuses to detach a task while any of its seven ends is linked, and lets
  only the carrier of the module a task's role names detach it (`tasks.part_reserved`). New
  tests: deleting an object with a task as the carrier fails, and succeeds with the task
  detached first; `discard` with `then: "delete"` of a mailing with someone else's task (with
  assignees, an escalation target and a record of an escalation) and with the module's own task
  left by timing, its list and progress object carrying tasks too; a replaced list, a row taken in
  again, a row deleted by `discard` and an old row of the upgrade carrying a task; a task with the
  role of another module is left and the delete fails; a person cannot detach the module's task.
- The test double of `mail` follows `mail` in `cancelCampaign`: a mail placed with an order
  keeps `sendStatus` `draft` (only its order goes and its send log says `withdrawn`), the orders
  are taken back also without a campaign, a cancelled campaign holds its mails back and may still
  be paused and resumed. New tests: the order to send at a closed mailing and at a mail whose
  mailing is missing is refused.
- The test double can hide objects from every query of the module, the carrier's included, while
  `mail` still finds them, and can fail the queries of a type. New tests: a failing campaign read
  and a campaign out of the carrier's sight leave the mailing as it is; a campaign `mail`
  confirms gone ends a sending and a stopped mailing; `mail` is asked only in a run that wrote
  nothing else; a stopped mailing watched and resumed goes on; a mailing of no mail, stopped, is
  not ended. The test of the keeper's rights reads the profile's entries instead of its lines.
- The test double knows the room of a mailbox (its `room` reference, else where it lies) and
  rights refused at one room, and checks `cancelCampaign` and `deleteCampaign` there as `mail`
  does. New tests: at most three calls per run; a failing call aborts the run and decides
  nothing; no further call once one ended a mailing; only `campaign: null` in a probe ends one;
  a mailing stopped half-way through its hand-over closes as `ended`; four mailings never
  confirmed do not keep a deleted campaign from being confirmed.
- The test double answers `deleteCampaign` with `probe: true` as `mail` 0.16.1 does: missing
  rights as `{probe: true, allowed: false, reason, mailing, mailbox}`, else with `allowed: true`.
  New tests: a probe without rights at `mail` leaves the mailing unconfirmed and costs a call;
  an answer without `allowed` is taken as before; `allowed: false` (or not a boolean) with
  `campaign: null` ends nothing; the rule of `allowed` for `discard` and the upgrade (`true`,
  `false`, absent, not a boolean); `discard` on `allowed: false` (or not a boolean) fails its
  step and releases and deletes nothing; the upgrade on `allowed: false` leaves the mailing
  waiting with `error:<reason>`, its campaign and mails in place.

## 0.4.0 (2026-12-25)

The module prepares finished mails at the module `mail` and hands them over by an order on each
mail; the state of a mailing is no attribute any more but the subtypes attached to it. Requires
kernel 0.13.0 (pre-releases of 0.13.0 count), `mail` with `compose` of a finished message
(`original: {ticket, sha256}`, `key`), the marker `mail:CampaignWrite`, `mail:SendOrder` and the
campaign operations (`pauseCampaign`, `resumeCampaign`, `cancelCampaign`, `deleteCampaign` with
`probe`), `tasks`, and the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones) for every list of more than 25 rows and
for every hand-over. The details are in
[the breaking changes](docs/developer/operations.md#breaking-changes-against-030).

### Breaking

1. The recipient list is an object of its own, `massmail:RecipientList`, linked from the mailing
   (`list`). `acceptList` takes it in (`loadRecipients` stays as another name for it) and answers
   `{mailing, list, state, prepared}`.
2. The preparation makes one mail per row at `mail` (`mail:compose` with the finished message as
   `original`, `campaign` the mailing, `key` the line), carrying the subtype `massmail:Recipient`.
   A row that is skipped or cannot be built becomes no mail but a `massmail:Row` of the mailing.
   `massmail:Delivery` is no longer written; it stays for frozen mailings of older versions.
3. The state of a mailing follows from its subtypes `massmail:Preparing`, `Prepared`,
   `Discarding`, `Approved`, `HandOver`, `Stopping` and `Closed`. `status`, `rows`,
   `checkedSeq`, `handedSeq`, `generator` and the other state attributes are deprecated, written
   by the module only, and emptied at open mailings by the upgrade.
4. `approve` attaches `Approved` and `HandOver`; the operations drone hands the mails over
   (`stepHandOver`) by attaching `mail:SendOrder`. There is no generator and no call of
   `mail:sendRendered` any more. `approve` takes no `autoSend`.
5. `stop`, `resume` and `stepCancel` replace `cancel`: stopping is the subtype `Stopping`, which
   pauses the campaign at `mail`; with `final` the drone withdraws the mails not yet sent in
   sections and the mailing is closed. `sendBatch`, `cancel`, `acknowledge` and `renderBatch`
   answer `massmail.unknown_operation`.
6. `discard` (or attaching `Discarding` with `then` alone) removes prepared mails again, then
   leaves a draft, prepares anew or deletes the mailing. A mailing with prepared mails is not
   deleted directly (`massmail.has_deliveries`).
7. Errors of the list as a whole stand at `Preparing.listError` and give the author the task
   `fix_list`. Failed work is counted by the kernel (`<Type>Failure`), not by the module; it
   gives no task. `failPrepare` and the new `failStep` count nothing and answer
   `{rolledBack: false}`.
8. Tasks: `fix_list`, `fix_rows`, `prepare_again`, `approve`, `closed`. They follow the state
   through an object hook; a transaction hook checks that the task fits the state.
9. New profile `handover` (operations drone: hand-over and ending); `preparer` also covers
   discarding. `author` and `approver` may stop, resume and end. The approver needs no right to
   send at `mail` any more.
10. A closed mailing is frozen once its author confirmed the closing task with `confirmClose`.
11. `minKernel` 0.13.0; the component uses the module interface 0.12.0.

### Added

- `progress` shows `state`, the subtypes with their numbers, the progress of the last work
  (`massmail:Progress`), the rows without a mail (`rows`) and the task.
- `skip {id, line, reason?}` and `unskip {id, line}` leave a row of a prepared mailing out or take
  it in again.
- The schedule `watch` closes mailings whose mails are all out, freezes closed ones once their
  closing task was confirmed, and brings tasks in step after changes no hook sees (a new version
  of the letterhead).
- The lifecycle hook `upgradeStock` brings mailings of 0.3.0 and earlier into this form.

### Changed before the release

Against earlier states of this unreleased version:

- **Discarding.** A writer who attaches `Discarding` directly gives `then` alone
  (`massmail.module_only` otherwise); the module detaches `Preparing` at once and writes the rest
  (`Discarding.since` is optional). New phase `release` between `cancel` and `mails`: mails still
  counted in the send window are released (`mail:deleteCampaign`) before they are deleted.
  `lock.held` and `version.changed` of `mail` are passed on; the drone retries from the phase
  written. `discard` with `then: "delete"` also needs the right to delete the mailing.
- **Discarding and approving cannot cross.** `discard`, `prepare`, `acceptList` and the steps of
  discarding write at the version of the mailing they read (`version.changed` otherwise); a step
  that finds the mailing approved only detaches `Discarding`.
- **Number of mails.** A prepared, not yet approved mailing must have as many mails as
  `Prepared.total` (`massmail.mails_mismatch`, 409). `checkDeliveries` looks only at mails created
  in the order or given `massmail:Recipient` in it.
- **Inputs changed during a preparation** make the mailing `changed`: the fingerprint of the
  inputs is taken with the first portion (`Preparing.input`). Only an input that is gone makes a
  checked mailing `changed` for its task; other errors of reading are passed on.
- **`approve` is `humanOnly`:** the kernel answers `operation.human_only` to agents, drones and
  module code; the module's own check (`massmail.human_required`) stays.
- **`confirmClose {id}`** (new) ends the closing task of a closed mailing and writes
  `Closed.closedAt` and `closedBy`; `watch` freezes the mailing afterwards. A task with a role
  cannot be set `done` or `cancelled`. `massmail.not_closed` (409) for a mailing that is not
  closed.
- **`watch`** lists only mailings that are not frozen, page by page, oldest first; writes at most
  200 per run (parameter `max`) and works for 6 seconds; answers
  `{visited, closed, frozen, tasks, left}`. More than 20000 open mailings of one kind:
  `massmail.too_many_open` (409).
- **Recipients go to `mail:compose`** as `to`, `cc` and `bcc`; `mail` builds the envelope and
  checks To and Cc against the message (`mail.header_mismatch`). Blind copies never appear in the
  message. The `Message-ID` is `massmail.<mailing>.<start of the preparation>.<line>@<domain>`,
  so a mailing prepared again gets new ids; `Date` is the time the mail was prepared.
- **Rights.** `author` only detaches `Preparing` and attaches `Discarding` (no write);
  `approver` no longer writes `HandOver`: `stepPrepare`, `stepDiscard` and `stepHandOver` are the
  work of the drones (profiles `preparer`, `handover`). The carrier profile `keeper` reads the
  four failure types.
- **`rights.denied`** of the module has status 404, as the kernel's.
- **Hand-over.** `stepHandOver` skips mails that carry a send log or are frozen.
- **`acceptList`.** A list of up to 25 rows (lines that are not empty) and 256 KiB is prepared
  within the call; an error of the template or the sender there no longer fails the call: the
  list is taken in and the drone does the work. A list linked to a draft directly attaches
  `Preparing` as `acceptList` does.
- **`watch`** skips a confirmed mailing that cannot be frozen (a failure or open work of another
  module on it) and counts it as `unfreezable`; it visits only mailings whose listed form shows
  work. New filter `freezable`.
- **The campaign** is deleted only when no mail of it from the mailbox is still open; otherwise
  `stepDiscard` answers `massmail.campaign_open` (409) and the drone tries again later.
- **Tasks** are detached also when the carrier cannot read all their ends.
- **A mailbox unlinked** from a prepared mailing makes it `changed`, also in `progress`.
- **`stepCancel`** answers `portion`.
- **`acceptList`** fails on errors of the kernel or `mail` on the short way; only errors of the
  module's own leave the work to the drone. Attaching `Discarding` with `then: "delete"` needs the
  right to delete the mailing.
- **Names.** The state types, their values, the row of a mail and the row without a mail have
  names in English and German (`i3cm/i18n`).
- **No mail without an original.** `mail:compose` is called with `original: {ticket, sha256}` and
  `key` (was `campaignKey`); `mail` checks From (the mailbox's sender address), To and Cc of the
  message and refuses a Bcc header (`mail.header_mismatch`). Rows that are skipped or cannot be
  built no longer get a placeholder mail but a `massmail:Row` (new type, part of the mailing,
  `line`, `values`, `skipped` or `error`); `massmail:Recipient` loses `skipped` and `error`.
  `checkDeliveries` counts mails and rows together against `Prepared.total`, each line once.
  Counts, `progress`, discarding and the hand-over follow. A key `mail` already holds fails the
  portion (`massmail.key_taken`, 409).
- **`skip` and `unskip`** (new) leave single rows out or take them in again while the mailing is
  checked; both write `Prepared` and its fingerprint anew (`massmail.not_checked`, 409, in any
  other state).
- **`dispatcher`** names the module's carrier: every preparation writes it, since `mail` stores
  the mails of a campaign only for the dispatcher the mailing names.
- **Discarding asks `mail` first** with `mail:deleteCampaign {probe: true}` (replaces the module's
  own query); cancelled mails in the send window are released only while the call cannot run
  into other open mails, else the other mails are deleted first. `massmail.campaign_open` names
  `open`, `sent` and `failed`.
- **A mail left without its row is stored again.** When `mail:compose` answers `existing` for the
  mailing and line with a mail that does not carry the row (left from before, by an older
  version of the module), the module deletes it and stores the row again (a mail that carries
  the row is done); `massmail.key_taken` only for a mail of the key that is sent, frozen or
  carries another row. The calls of `mail` and the order that writes the rows are one
  transaction: a portion whose order fails leaves no mail behind, so the module deletes nothing
  afterwards and takes no mail over.
- **The carrier makes mails.** The profile `keeper` holds read, create, write and delete at
  `dms:Document` and `mail:MailAttachment` in the room `root` beside `mail:Mail`: a right on
  `mail:Mail` does not cover the inherited document part, and without it `mail` refused every new
  mail of the carrier (`acceptList` failed with `mail.not_sender`).
- **Hooks as the kernel runs them.** An update or delete runs the hooks of every type an object
  carries. `checkRecipient` refused every update of a mail of a mailing by anyone but the
  carrier, so `mail` could neither send nor cancel such a mail; it now refuses only an update that
  writes `massmail:Recipient`. `checkModuleOnly` refused a writer's update of a prepared mailing
  (its template) and `final` at `Stopping` set directly, through the hooks of the other subtypes
  the mailing carries; an update that does not write the hooked type passes.
- **The order to send is attached by whoever `mail` lets.** `mail` writes `mail:SendOrder` as its
  own carrier, also when the module hands the mails over; `checkRecipient` refused every order
  not written by the module's carrier. It now lets any account attach the order to a mail of a
  mailing that may send: approved, not closed and not ending, or a mailing of 0.3.0 or earlier
  with `status` `approved` that is not closed (whether or not `upgradeStock` has looked at it
  yet). A mailing that is not approved still gets no order to send, nor does a draft of an older
  version. The hook no longer claims to run on `detach`.
- **Discarding works every mailbox of the campaign**: the one linked and every one a mail of the
  campaign names (kept at `Discarding.mailboxes`, new), so a mailing whose mailbox changed or was
  unlinked is discarded completely (`massmail.no_sender` no more) and a new preparation makes one
  mail per row. Mails left in the send window are released only while no other mail of the
  mailbox is open; otherwise `massmail.campaign_open`. A step reads past mails already sent to
  find those to delete. With mails in more than 20 mailboxes `discard` answers
  `massmail.too_many_mailboxes` (409).
- **The upgrade empties `status` at every mailing**, closed ones too, but only once no unfrozen
  mail of its campaign (whatever mailbox it names, or none) can go out at `mail` any more. The
  lifecycle hook `upgradeStock` makes no call of `mail`, so `mail` can never hold it up: in
  sections of 25, walked by a cursor in its state, it brings over what needs nothing of `mail`
  (an approved mailing none of whose mails can still go out, a cancelled one without an unfrozen
  mail, a draft without any mail) and leaves every other waiting: it keeps `status`, gets the
  reason at `upgradeWaiting` and `upgradeWaitingAt` (`pending`, `queued:<mail>`, …; shown by
  `progress` as state `upgrade_pending`, and in the params of `massmail.upgrade_pending`) and is
  counted in `state.waitingCount` (the first 100 named in `state.waiting`). A later upgrade leaves
  waiting mailings as they are. The new schedule `watchUpgrade` (every five minutes) tries one of
  them per run, in turn, with the calls of `mail`: a mailing not approved has its campaign
  cancelled where there is one or a mail of it names the mailbox (so a cancelled campaign stops a
  later sending), a draft has its mails that never went out deleted (200 per try) and then its
  campaign, so that it is prepared with a new one; a finished (`cancelled`) mailing keeps its mails
  as records. A mail sent but not frozen yet keeps a draft waiting until `mail` freezes it. Every
  try writes the reason and the time; a call that fails discards only that run. `discard` tries a
  waiting mailing again and brings it over. An error of the module's own is
  kept as the reason (`error:<id>`). The carrier cancels and deletes the campaigns of old
  mailings by the marker `create@mail:CampaignWrite`, not as their dispatcher. More than 20000
  waiting mailings of an older version are `massmail.too_many_open`. A section of the hook works
  for 6 seconds at most and reads at most 200 mails of an approved mailing (`counting` with
  more); `watchUpgrade` reads only the mailings that wait, `discard` of one stops after 6 seconds.
  A finished mailing loses its old `dispatcher` (the approving person), so `mail` lets nobody
  queue under its campaign again. The section's time counts from its start; `state.page` names
  only the mailings of the current page worked already. A mailing with `status` but without
  `upgradeWaiting` (restored after the upgrade) is left by `watchUpgrade` to the upgrade hook of
  the next version, which works it as new. The module never writes `status`.
- **`approve` requires `fingerprint`**: without it `massmail.fingerprint_required` (400), another
  one than `Prepared.fingerprint` is `massmail.fingerprint_mismatch` (409); prepared mails without
  a fingerprint are `massmail.not_approvable`. `preview` answers the
  fingerprint as well.
- **`skip` and `unskip`** write the task in the same order; the `Message-ID` of a row taken in
  again carries the time in microseconds and the fingerprint before the call.
- **The carrier profile `keeper`** holds the marker `create@mail:CampaignWrite` in the room
  `root`, so that `mail` lets it write the unsent mails of its campaigns. A prepared mail lies in
  no folder at `mail` until it is sent.
- **Documented limit.** Four eyes compares the approver only with the account that created the
  mailing.

### Known limits of this version

- The preparation and the hand-over run portion by portion, each portion one order: prepared
  mails are visible at `mail` before the preparation is complete, and a hand-over stopped in the
  middle has handed over the portions before. One transaction over all portions follows when the
  kernel gives module code a transaction of its own.
- Module code cannot yet report a failure to the kernel (`fail`): a step that fails for good
  answers an error with `params.final`.
- The numbers of a mailing are counted by reading its mails page by page.
- The kernel does not check the version of `mail`: the module needs one with `compose` of a
  finished message, `mail:SendOrder` and the campaign operations.
- Old mailings the upgrade left waiting come over at the pace of `watchUpgrade`: one every five
  minutes, in turn. A campaign with more than 2000 unfrozen mails that are not deleted (withdrawn ones)
  keeps its mailing waiting until `mail` freezes them.

## 0.3.0

A list is taken in with one call and prepared in portions by the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones) (0.4.0 or later) or by hand. Requires
kernel 0.12.8, `tasks` 0.7.0-alpha.11 and `mail` 0.13.6 or later.

### Breaking

1. `loadRecipients` is called once and answers `{mailing, prepare, task?}`. `rows`, `loaded`,
   `left`, `skipped`, `columns` and `fields` are no longer in the answer; `progress` tells them.
2. `loadRecipients` without `upload` is `massmail.bad_params`.
3. `loadRecipients` no longer refuses a faulty list. `massmail.bad_list`, `bad_rows`,
   `missing_columns` and `too_many_rows` stand as the error state of the preparation in
   `prepare.error`. A list over 16 MiB is `massmail.list_too_large` there.
4. `renderBatch` is gone and answers `massmail.unknown_operation`. The preparation checks the
   mails; `prepare` asks for a check again, `stepPrepare` does it by hand.
5. Without the operations drone and without `stepPrepare` by hand, a list of more than 25 rows (or
   256 KiB) is not loaded.
6. A second list is taken as long as no row is created.
7. The status `rendering` is no longer written; `progress` shows the check in `prepare`.
8. During a portion of the drone, a write of the mailing, `cancel` included, fails with
   `lock.held` and is repeated.
9. `approve` refuses with `massmail.loading` while the preparation runs, and with
   `massmail.changed` once someone changed the template after the check.
10. The first `cancel` answers `more: true` also when only the part of the preparation or a task is
    left to detach.
11. `requires` names `tasks`.
12. The profiles `reader`, `author`, `approver` and `keeper` carry rights at `tasks:Task` and
    `massmail:Preparing`. New is `preparer`, for the account of the operations drone.
13. New state attributes, written by the module only: `checkFailed`, `failedRows`, `failedAckAt`,
    `handRestingSince`, `taskDue`; new part type `massmail:Preparing`. `listOptions` carries
    `filename` and `mediaType`; `listSha256` is the kernel's value.
14. The module has a schedule (`watch`, hourly).
15. A mailing can carry a `tasks:Task`; its `subject` names the state and a detail, not the
    mailing.
16. Values under `tasks:Task` at a mailing pass the hook of the mailing.

### Added

- `prepare`, `stepPrepare`, `failPrepare`, `acknowledge`; `progress` answers `prepare`.
- Tasks of the module `tasks` follow the state of a mailing.
- The hourly check `watch`.

The details: [docs/developer/operations.md](docs/developer/operations.md#breaking-changes-against-020).

## 0.2.0

The module hands approved mails to `mail:sendRendered` and has no sending queue of its own; the
SES events moved to the module `mail-ses`. Breaking against 0.1.0, see
[docs/developer/operations.md](docs/developer/operations.md#breaking-changes-against-010).
