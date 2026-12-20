# Architecture

The module is a thin layer over the `mail` module: it does not write or send messages itself, it
hands the approved mails to `mail` in packages, and `mail` queues and sends them. What comes later
is in [Later milestones](#later-milestones).

## Parts

| Part | Where | What it does |
|---|---|---|
| Module declaration | [`i3cm/`](../i3cm) | Types, profiles, filters, operations and hooks in TypeScript, compiled to the kernel's catalog |
| Operations | [`ops/`](../ops) | Module code as a WebAssembly component (`ops/component`), the logic as a plain Rust crate (`ops/logic`) so it can be tested without a kernel, against a fake kernel (`ops/logic/src/fake.rs`) |
| Mail merge | kernel crate `i3cm-text`, feature `merge` | Fills the template per row, frames it with the letterhead and returns the HTML part, the text part and the inline images; the same code builds the mails of the `mail` module |
| Sample | [`examples/club-invitation`](../examples/club-invitation) | A template, a letterhead and a list to try the module with |
| CI stand-in | [`ci/mail`](../ci/mail) | The types of the `mail` module this module refers to, for the type check in CI only, until `mail` is published |

The module depends on the kernel modules `base` (accounts), `mail` (the mailbox a mailing is
sent from) and `tasks` (the task a mailing carries while a person has to act on it). It sends
nothing itself and holds no credentials.

Versions: this state of the module is `0.3.0`; `0.2.0` loaded a list in calls of 40 rows and
checked it with `renderBatch` ([CHANGELOG](../CHANGELOG.md)), `0.1.0` had its own sending queue
and the SES events. It needs kernel 0.12.8: the profiles say whom they are for (`assign`),
and on 0.12 the rights of a mailing reach its rows, which the hook `checkRow` answers. It needs
`tasks` 0.7.0-alpha.11 or later, which takes a task with a responsible role from another module's
carrier. It needs
`mail` 0.13.6 or later, for `sendRendered`, `cancelCampaign`, the mailbox attribute `sendFrom`,
and the right to create mails at a mailbox without an assignment at its room.

## The life of a mailing

```text
createMailing ──► draft ──loadRecipients (once)──► up to 25 rows: rows created and checked in the call
                    │                              more: part massmail:Preparing attached
                    │
                    ├─ stepPrepare … (operations drone, or by hand): read the list, create the rows
                    │  (40 per portion), check them (25 per portion) ──► the part detached
                    │
                    ├─ preview (any row, nothing stored)
                    │
                    └─ every row checked (rendered or renderFailed); prepare asks for a new check
                                             │
                    approve (a person) ──────┘  creates the Approval and a generator,
                                             │  mailing approved, dispatcher = the approver
                    generator, once a minute, as the approver (or the approver by hand):
                    sendBatch … ──► mail:sendRendered (a package) ──► mail queues and sends
                                             │
                    with the last row the generator removes itself

                    cancel (author or dispatcher) ──► cancelled; further cancel or the generator:
                                                      mail:cancelCampaign … until more is false
```

1. **Create.** `createMailing` stores the template (subject, body in Markdown, HTML or text,
   placeholders `{{ column }}`, see [developer/templates.md](developer/templates.md)), the mailbox
   it is sent from, optionally a letterhead and the recipient settings. It checks the template and
   the sender address first and returns the columns the template uses.
2. **Take the list in.** `loadRecipients` is called once with an uploaded list (CSV, XLSX, ODS
   or JSON, at most 2000 rows and 16 MiB) and stores it as the content of the mailing, keeping the
   SHA-256 the kernel names (`listSha256`) and the reading options (`listOptions`). It refuses
   only what the caller can mend (no upload, no right, no draft, rows created already); an error
   in the list is recorded as the error state of the preparation, by line number and column. A
   list of at most 25 rows and 256 KiB takes a short way: read, loaded and checked within the
   call. Any other list is marked for the preparation: the part `massmail:Preparing` is attached,
   and the operations drone works through it with `stepPrepare`, or a person does by hand. See
   [developer/operations.md](developer/operations.md#taking-a-list-in).
3. **Prepare.** Each portion of `stepPrepare` does one bounded piece: the first reads the list,
   checks every column the template and the settings name and every address, and creates the
   first 40 rows; the next create 40 more; then the rows are checked in `seq` order, at most 25
   per portion, moving the pointer `checkedSeq` behind them. The rows are numbered `seq`: rows
   that name no per-row file first, then by the file they name, within that by line. Checking a
   row builds it as one entry for `mail` (subject, recipients, HTML and text part, inline images,
   attachments, headers), checks it against the rules of `mail` and keeps the subject, the size
   and a hash of the parts (`partsHash`) at the row. It stores **no message**: `mail` writes the
   message when the row is handed over. A row that `mail` would refuse fails at its row
   (`renderFailed`). The mailing keeps a fingerprint (`renderedHash`) of everything the mails are
   built from, the sender address included; when any of it changes, `prepare` asks for a new
   check, and its first portion sets the checked rows back to `pending`, at most 50 per portion
   from the pointer down, before it checks again. The status `rendering` is no longer written.
4. **Preview.** `preview` builds the entry of one row and returns its parts and size without
   storing anything.
5. **Approve.** `approve` is given by a person, never by an agent or a drone. It is accepted only
   when the list is loaded, every row is there and checked, none failed, nothing changed since and
   the caller names the number of mails; the caller must also be allowed to create mails at the
   mailbox (`mail:importer` or `mail:clerk`; `massmail.not_sender`). It stores a `massmail:Approval`
   in the caller's identity, with the fingerprint of the mailing and one hash per block of 20 rows
   (`rowHashes`), and sets the mailing to `approved`, with the caller as `dispatcher` and the sender
   address of the moment. With `fourEyes` on, the author of the mailing may not approve it (the
   account in `createdBy` and the account the kernel records as its creator), and a mailing that
   names no author is not approved. Unless `autoSend` is `false`, it also creates a generator of the
   kernel in the caller's identity that calls `sendBatch` once a minute. Nothing is queued yet.
6. **Hand over.** The generator calls `sendBatch` once a minute, in the identity and with the
   rights of the person who approved, until `more` is false, and then removes itself; the person
   may also call it by hand, and must when there is no generator. Each call
   checks the mailing, the approval and the blocks of rows it reads against the approval,
   computes the fingerprint of the mailing again, builds the next mails again, compares each with
   its `partsHash`, and hands them to
   `mail:sendRendered` as one package of at most 20 mails and 2 MiB; then it moves the pointer
   `handedSeq` behind them. `mail` reads the attachments by id during the call; if one changed
   since it was hashed, the order is aborted with the mails. `mail` queues the mails and sends
   them. After three failed runs in a row the kernel lets the generator rest; the person calls
   `sendBatch` by hand (with a smaller `limit`, or `giveUp` for one row) and sets it going again
   with `resume`. See
   [developer/operations.md](developer/operations.md#handing-over-sendbatch) and
   [decisions/0018](decisions/0018-a-generator-hands-over.md).
7. **Cancel.** `cancel` stops a mailing at any time, in two steps; the author and the person who
   approved may call it. The first call writes only the status of the mailing and does not call
   `mail`, so no refusal of `mail` can undo it (repeat it on `version.changed` or `order.retry`):
   nothing more is handed over. Mails already queued at `mail` keep going out until they are
   cancelled: every further call (and every run of the generator) cancels up to 50 of them with
   `mail:cancelCampaign`, until `more` is false, so the caller calls `cancel` again at once. With
   `mail` before 0.15 only the dispatcher can make these further calls, with `mail` 0.15 and later
   anyone who may send from the mailbox and read the mailing. The call that gets `more: false`
   removes the generator, also a resting one. A mailing that names a generator is not deleted. See
   [decisions/0019](decisions/0019-stopping-in-two-steps.md).

[developer/walkthrough.md](developer/walkthrough.md) shows these steps as HTTP calls.

## Who writes what

The state of a mailing (`status`, `createdBy`, `renderedHash`, `checkedSeq`, `approvedBy`,
`approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`, `loaded`,
`listOptions`, `handedSeq`, `handedAt`, `generator`, `checkFailed`, `failedRows`, `failedAckAt`,
`handRestingSince`, `taskDue`) is
written by the module's operations: they
check the caller, then write as the module's carrier `system` with the profile `keeper`. A hook
(`checkMailing`) refuses every other write of these attributes, under whatever type key an
operation gives them (the kernel files a value under the type that defines it, a subtype's key
included), demands `createdBy` of the caller on every create, keeps `fourEyes` on once set,
keeps the columns the rows depend on while the list is being loaded (`massmail.loading`), and
refuses any change to an approved or cancelled mailing, its mailbox or its letterhead.

The task of a mailing (a `tasks:Task` part) is attached, written and detached by the carrier as
well, after each operation that changes the state it follows, within the same call; people work on
it (status, notes) under the rules of the module `tasks`, and `checkMailing` passes those values as
the task's ([0020](decisions/0020-tasks-follow-the-state-of-the-mailing.md)). The write of the
task is the carrier's own write with `expectVersions`: when another call wrote the mailing
meanwhile it fails (`version.changed`, or `order.retry` on kernel 0.12.8), and since operation and
task run in one order of the kernel, the whole call is rolled back, a hand-over to
`mail:sendRendered` included: nothing is written, and the call is repeated. A change a person makes
to the template, the recipients, the mailbox or the letterhead of a checked draft reaches the hook
`noteChange`, which empties `renderedHash` and turns the task `approve` into `check_needed` for
the author, in one write of the carrier. What no call changes is the business of the module's one
schedule, `watch`, which runs every hour as the carrier
([0021](decisions/0021-one-hourly-check-no-schedule-per-mailing.md)): it notices a resting
generator (`handRestingSince`, the task `handover_stopped` for the dispatcher) and brings in step
the tasks no call did, at most one write per mailing, without `expectVersions`. A run is one order
of the kernel; a write of it that fails discards the whole run.

The part of the preparation (`massmail:Preparing`) is the module's as well: `prepare` attaches it,
and `stepPrepare`, called by the operations drone of i3cm-drones or by hand, reads, loads and
checks the list in portions and detaches it with the last row, each portion one write of the
carrier at the version read ([0022](decisions/0022-one-step-operation-for-drone-and-hand.md)).
The drone's profile `preparer` reaches the part only, which lets it see and lock the mailings
being prepared; the hook `checkPreparing` refuses every write of the part but the carrier's. A
final error of the list stays at the part, without a value of the list
([0023](decisions/0023-final-list-errors-are-recorded-by-the-module.md)).

The rows are the module's too, and here the rights alone do not hold: a row is a part of its
mailing, and on kernel 0.12 the rights on a whole reach its parts, so whoever may write a mailing
could write its rows. The hook `checkRow` therefore refuses every create, change and delete of a
row by anyone but the carrier, in every state of the mailing (`massmail.module_only`); attaching
and detaching the type run the same hook. Rows deleted together with their mailing run no hooks
of their own, so deleting a mailing deletes its rows. Rows are fixed once loaded: a wrong value
in a row needs a new mailing. See [developer/operations.md](developer/operations.md#hooks),
[decisions/0003](decisions/0003-the-module-owns-the-state.md) and
[decisions/0014](decisions/0014-rows-are-fixed-once-loaded.md).

Approvals are created by `approve` in the approver's identity (the right to create one is the
right to approve). The hook `checkApproval` lets nobody but the module change or delete an
approval, and checks at the end of the order that creates one that it matches its mailing: the
mailing approved by the same person at the same time, with the same fingerprint, and no second
approval. An approval made by hand is refused. See
[decisions/0016](decisions/0016-the-approval-fingerprints-the-rows.md).

## Limits

| Limit | Value |
|---|---|
| Rows per mailing | 2000 |
| Size of the recipient list | 16 MiB |
| Rows loaded and checked within `loadRecipients` or `prepare` | 25 (and a list of at most 256 KiB); more go to the preparation |
| Rows created per portion of `stepPrepare` | 40 |
| Rows checked per portion of `stepPrepare` | 25; the portion stops after about 2 seconds |
| Rows reset per call after a change | 50 |
| Rows handed over per `sendBatch` | default and at most 20, at least 1; at most 2 MiB, one per-row file per package; the call stops building after about 2 seconds |
| Runs of the generator | one per minute, one package each: 20 rows a minute; one mail a minute when every row names its own file |
| Mails per package with one attachment for all | as many as fit into 2 MiB with the attachment counted at every mail: 12 with an attachment of 120 KB |
| Mails cancelled at `mail` per further `cancel` | 50 |
| Size of one mail (`maxMailSizeKb`) | default and at most 2 MiB, counted as `mail` counts it: the base64 length of HTML, text, images and attachments |
| Recipients, images, attachments of one mail | 100, 100, 50 |
| Size of one asset | 16 MiB |
| Assets of a mailing or letterhead | 500 |
| Bytes of the assets (roles `asset` and `attachment`) of a mailing and its letterhead together | 8 MiB |

- **Time per call.** The kernel gives an order of module code 10 seconds (`module.timeout`) and
  aborts it as a whole after that; an aborted call wrote nothing and can be repeated. Every call
  writes at most 50 rows and the mailing: a portion of `stepPrepare` 40 rows to create, 25 to
  check or 50 to reset, `loadRecipients` and `prepare` 25, `sendBatch` the rows `mail` refused (at
  most 20). A portion of `stepPrepare` reads only the rows it checks, `sendBatch` the blocks of 20 its package lies in (at most 40 rows); `approve` is the one
  operation that reads every row of a mailing. Every call that builds mails reads all assets
  again, at most 8 MiB, and the per-row file of its package, at most one mail's size; so the work
  before the first mail of a call is bounded, and every call builds at least one.

### Measured

Measured on a test installation with kernel 0.12.6 and mail 0.13.6, SMTP catcher (median of
several calls; the times depend on the installation):

| What | Time |
|---|---|
| loading 40 rows (measured with 0.2.0, the same work as a portion of `stepPrepare`) | about 0.6 s |
| checking 25 rows (measured with 0.2.0, the same work as a portion of `stepPrepare`) | about 0.4 s |
| `approve`, 2000 rows | 0.8 s |
| `sendBatch`, 20 rows | about 3 s |
| `sendBatch`, 1 row with its own file | about 0.7 s |
| further `cancel`, 40 mails | 0.85 s |
| Generator, 2000 rows | 20 rows a minute, done in about 100 minutes |
| Loop by hand, one file per recipient | about 80 rows a minute |

Every call stays well within the 10 seconds of an order.

## Decisions behind this state

The own sending queue is gone, and the approved mails are handed to `mail:sendRendered` in packages
([0005](decisions/0005-a-thin-layer-over-mail.md)), in the identity of the person who approved
([0008](decisions/0008-handed-over-in-the-approvers-identity.md)), by a generator in that identity
([0018](decisions/0018-a-generator-hands-over.md)), each checked against the approval when it is
handed over ([0010](decisions/0010-cross-check-at-hand-over.md),
[0016](decisions/0016-the-approval-fingerprints-the-rows.md)) and moved by a pointer
([0017](decisions/0017-handing-over-moves-by-a-pointer.md)); a mailing is stopped in two steps
([0019](decisions/0019-stopping-in-two-steps.md)); the mails are built with the kernel's mail merge
([0001](decisions/0001-one-function-builds-every-mail.md)); a row is no longer a delivery but the
row and the result of its check, with `partsHash`; the module freezes nothing
([0011](decisions/0011-the-module-freezes-nothing.md)) and refuses SVG images
([0012](decisions/0012-no-svg-images.md)); the list is loaded in portions and its rows are fixed
([0014](decisions/0014-rows-are-fixed-once-loaded.md)), or prepared in portions by the operations
drone or by hand ([0022](decisions/0022-one-step-operation-for-drone-and-hand.md),
[0023](decisions/0023-final-list-errors-are-recorded-by-the-module.md)); the SES events left the
module ([0006](decisions/0006-provider-events-in-their-own-module.md)). With `sesConfigurationSet`,
every mail handed to `mail` carries the header `X-SES-MESSAGE-TAGS`, and each package the header
`X-SES-CONFIGURATION-SET`.

## Events of the provider

Amazon SES reports deliveries, bounces and complaints after sending. They are recorded by a
separate module, `mail-ses`, in its own repository, for every mail sent through SES. `massmail`
does not require it and never calls it; it only puts the tags into the mails by which a report is
matched to its mail: `massmail-mailing` and `massmail-delivery` in `X-SES-MESSAGE-TAGS` (with
`sesConfigurationSet`), which equal `campaign` and `campaignKey` of the `mail:Mail`. See
[decisions/0006](decisions/0006-provider-events-in-their-own-module.md).

## Later milestones

Decided in direction, neither specified in detail nor scheduled:

- **The letterhead as an object of the base.** The letterhead becomes an object next to the mail
  object, shared by single mails, drafts and mailings. Until then `massmail:Letterhead` and its
  assets stay as they are. See
  [decisions/0009](decisions/0009-the-letterhead-is-an-object-of-the-base.md).
- **Suppression list.** The module keeps no list of addresses that must not be written to again,
  and nothing holds a mailing back because an address bounced or complained before. Where such a
  list belongs is open. See [decisions/0013](decisions/0013-no-suppression-list-yet.md).
- **Pages in the web interface.** The module is used through its operations; it declares no pages
  of its own.
