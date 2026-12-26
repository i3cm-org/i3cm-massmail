# Architecture

The module is a thin layer over the `mail` module. It keeps the mailing and its recipient list,
prepares one finished mail per row in the mailbox of the mailing, lets a person approve them, and
gives every mail the order to send. `mail` queues, sends and keeps the mails. The module
sends nothing and holds no credentials. What comes later is in
[Later milestones](#later-milestones).

## Parts

| Part | Where | What it does |
|---|---|---|
| Module declaration | [`i3cm/`](../i3cm) | Types, profiles, filters, operations, the schedule and hooks in TypeScript, compiled to the kernel's catalog |
| Operations | [`ops/`](../ops) | Module code as a WebAssembly component (`ops/component`), the logic as a plain Rust crate (`ops/logic`) so it can be tested without a kernel, against a fake kernel (`ops/logic/src/fake.rs`) |
| Mail merge | kernel crate `i3cm-text`, feature `merge` | Fills the template per row, frames it with the letterhead, returns the HTML part, the text part and the inline images, and writes the finished message |
| Sample | [`examples/club-invitation`](../examples/club-invitation) | A template, a letterhead and a list to try the module with |
| CI stand-in | [`ci/mail`](../ci/mail) | The types of the `mail` module this module refers to, for the type check in CI only, until `mail` is published |

The module depends on the kernel modules `base` (accounts), `mail` (the mailbox, the mails, the
order to send, the campaign) and `tasks` (the task a mailing carries while a person has to act on
it). The work in portions is done by the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones).

Versions: this state of the module is `0.4.0`. It needs kernel 0.13.0 (pre-releases of 0.13.0
count): subtypes as processing types with failures counted by the kernel, object hooks on attach
and detach, transaction hooks, lifecycle hooks. It needs a `mail` with `compose` of a finished
message, `mail:SendOrder` and the campaign operations `pauseCampaign`, `resumeCampaign`,
`cancelCampaign` and `deleteCampaign`. Earlier versions: `0.3.0` kept rows of its own and handed
them to `mail` in packages through a generator; `0.2.0` loaded a list in calls of 40 rows; `0.1.0`
had its own sending queue and the provider's events ([CHANGELOG](../CHANGELOG.md)).

## The life of a mailing

```text
createMailing ──► draft
                    │  acceptList: the list becomes a massmail:RecipientList,
                    ▼  massmail:Preparing attached
                 preparing ── stepPrepare … (operations drone; 25 rows per portion):
                    │         one finished mail per row at mail (mail:compose),
                    │         each carrying massmail:Recipient
                    │         error of the whole list ──► prepare_failed, task fix_list
                    ▼
                 checked  (or checked_with_errors; after a change: changed)
                    │         discard ──► discarding ── stepDiscard … ──► draft | preparing | deleted
                    │  approve (a person): massmail:Approval, Approved and HandOver attached
                    ▼
                 handing_over ── stepHandOver … (50 mails per portion): mail:SendOrder
                    ▼
                 sending ── mail sends ──► watch (hourly): closed, reason sent
                    │
                    │  stop ──► stopped (campaign paused) ── resume ──► back
                    │  stop final ──► ending ── stepCancel … ──► closed, reason ended
                    ▼
                 closed ── confirmClose (the author) ──► watch: frozen
```

1. **Create.** `createMailing` stores the template (subject, body in Markdown, HTML or text,
   placeholders `{{ column }}`, see [developer/templates.md](developer/templates.md)), the mailbox
   it is sent from, optionally a letterhead and the recipient settings. It checks the template and
   the sender address first and returns the columns the template uses.
2. **Take the list in.** `acceptList` is called with an uploaded list (CSV, XLSX, ODS or JSON, at
   most 5000 rows and 16 MiB). The list becomes an object of its own, a `massmail:RecipientList`
   the mailing points to, and the module attaches the subtype `massmail:Preparing`. Only what the
   caller can mend is refused; the content is read by the preparation. A list of at most 25 rows
   and 256 KiB is prepared within the call.
3. **Prepare.** The operations drone calls `stepPrepare` portion by portion. Every row becomes one
   mail of `mail`: the module builds the finished message and creates the mail with `mail:compose`
   in the mailbox of the mailing, with the mailing as campaign and the line as campaign key, and
   attaches `massmail:Recipient` to it. A row that is skipped or cannot be built becomes no mail
   (`mail` stores none without a finished message) but a `massmail:Row` of the mailing; the author
   may leave further rows out (`skip`) or take them in again (`unskip`). An error of the list as a whole is kept at the
   preparation and gives the author a task. The last portion attaches `massmail:Prepared` with
   the numbers and two fingerprints: of the inputs as they were when the preparation started, and
   of the prepared mails.
4. **Preview.** `preview` builds the mail of one row and returns its parts and size without
   storing anything.
5. **Change and discard.** A prepared mailing may still be changed; it then counts as `changed`
   and is not approved as it is. `discard` removes the prepared mails again, portion by portion,
   and leaves a draft, prepares anew, or deletes the mailing.
6. **Approve.** `approve` is given by a person, never by an agent or a drone, for a checked
   mailing without faulty rows, with the number of mails that go out. It creates a
   `massmail:Approval` in the caller's identity with the fingerprint of the prepared mails. The
   module attaches `massmail:Approved` and `massmail:HandOver` and freezes the list. With
   `fourEyes` the author may not approve.
7. **Hand over.** The drone calls `stepHandOver` portion by portion: it checks that the approval
   still fits the preparation and attaches `mail:SendOrder` to every mail. From then on
   sending belongs to `mail`.
8. **Stop, resume, end.** Attaching `massmail:Stopping` (by `stop` or directly) pauses the
   campaign at `mail`; detaching it resumes. With `final` the drone cancels the campaign in
   sections (`stepCancel`) and the mailing is closed with reason `ended`.
9. **Close.** The hourly check `watch` closes a mailing whose mails are all out (reason `sent`),
   with the numbers counted over its mails. A closed mailing gets a closing task; once its author
   confirmed it (`confirmClose`), the next check freezes the mailing.

[developer/walkthrough.md](developer/walkthrough.md) shows these steps as HTTP calls,
[developer/operations.md](developer/operations.md) every operation, the step contract, the hooks
and the errors.

## Who writes what

**The mailing** (template, mailbox, letterhead, list) is written by its author with the kernel's
own rights. The hook `checkMailing` keeps it unchanged while it is prepared or discarded and once
it is approved, keeps `fourEyes` on, and refuses to delete a mailing with prepared mails.

**The state** is the subtypes, and they are the module's: the operations check the caller, then
attach, write and detach them as the module's carrier `system` with the profile `keeper`. The hook
`checkModuleOnly` refuses everyone else, with three exceptions that are meant as ways to act: a
writer of the mailing detaches `Preparing` (stop the preparation) and attaches `Discarding` (with
`then` alone; the module writes the rest); the author and an approver attach and detach `Stopping`
and set `final`. So a person can act with a plain order of the kernel as well as with an operation
([0026](decisions/0026-the-state-follows-from-subtypes.md)).

**The work in portions** is done by the operations drone. Each kind of work is a subtype that is a
processing type of the kernel (`Preparing`, `Discarding`, `HandOver`, `Stopping` with `final`) and
has a filter the drone finds it by. The drone's profiles (`preparer`, `handover`) reach these
subtypes only; the step operations do the work as the carrier. The profiles for persons carry no
write on `Preparing`, `Discarding` and `HandOver`, so these steps are not theirs. The kernel
counts failed attempts and attaches the failure type; the module counts nothing
([0031](decisions/0031-the-kernel-counts-failed-work.md)).

**The mails** are objects of `mail` in the room of the mailbox, created by the module's carrier
through `mail:compose`. The part `massmail:Recipient` on them is the module's, and the hook
`checkRecipient` lets only the module give such a mail the order to send, only once the mailing is
approved, and never an order to deposit it in the archive
([0027](decisions/0027-prepared-mails-live-at-mail.md)).

**The approval** is created by `approve` in the approver's identity (the right to create one is
the right to approve). The hook `checkApproval` lets nobody but the module change or delete it,
and checks at the end of the order that creates one that the mailing's `Approved` links to it. An
approval made by hand is refused.

**The task** of a mailing (a `tasks:Task` part) is written by the object hook `syncTask` as the
carrier, whenever a subtype is attached or detached or the mailing changes; the transaction hook
`checkTask` refuses any order that leaves a mailing with a task that does not fit its state
([0028](decisions/0028-tasks-from-an-object-hook-checked-by-a-transaction-hook.md)). What no hook
sees is the business of the one schedule, `watch`: mails that are all out, a closing that was
confirmed, a letterhead that changed
([0021](decisions/0021-one-hourly-check-no-schedule-per-mailing.md)).

**Stopping** is a subtype too. The hook `onStopping` pauses and resumes the campaign at `mail`;
ending is work of the drone ([0029](decisions/0029-stopping-is-a-subtype.md)).

## What the approval guarantees

- The approval names the fingerprint of the prepared mails (`Prepared.fingerprint`), which covers
  the fingerprint of the inputs, the number of rows, the rows skipped and a running digest of the
  parts of every mail in the order of the list; leaving a row out or taking it in later writes it
  anew.
- Between preparation and approval, a change of the template, the mailbox, the letterhead, the
  list or an asset makes the mailing `changed`, and `approve` refuses.
- After the approval nothing of the mailing changes, its list is frozen, and nobody but the
  module writes `massmail:Recipient` or attaches `mail:SendOrder` to a mail of the mailing.
- Every portion of the hand-over compares the fingerprint of the approval with the one of the
  preparation first.
- The mails themselves are finished messages at `mail`: what is sent is what was prepared. They
  are not built again at the hand-over. Protecting a mail between its preparation and its sending
  is `mail`'s part; the module does not read a prepared message again.

## Limits

| Limit | Value |
|---|---|
| Rows per mailing | 5000 |
| Size of the recipient list | 16 MiB |
| List prepared within `acceptList` | at most 25 rows and 256 KiB, as far as 4 s allow (the rest is left to the drone) |
| Rows per portion of `stepPrepare` | 25; fewer once the mails of the portion reach 8 MiB or 4 s have passed since the call began, at least one |
| Mails deleted per call of `stepDiscard` | 25; fewer once 3 s have passed since the call began, at least one |
| Mails handed over per portion of `stepHandOver` | 50; fewer once 3 s have passed since the call began, at least one |
| Mails never handed over deleted per call of `stepCancel` | 25; fewer once 3 s have passed since the call began, at least one |
| Mails and rows `discard` asks about before it starts | 100 (the steps ask about every portion) |
| Attempts of failed work before the kernel attaches the failure type | 3 |
| Mailings one run of `watch` writes, and the time it starts new work | 200, 4 s |
| Open mailings of one kind `watch` lists | 20000 |
| Mailings per section of the upgrade, old rows deleted per call and mailing | 10, 200 |
| Size of one mail (`maxMailSizeKb`) | default and at most 2 MiB, counted as `mail` counts it: the base64 length of HTML, text, images and attachments |
| Recipients, images, attachments of one mail | 100, 100, 50 |
| Assets of a mailing or letterhead | 500 |
| Bytes of the assets (roles `asset` and `attachment`) of a mailing and its letterhead together | 8 MiB |

Every call is one order of the kernel with the kernel's time limit; a call that runs longer is
aborted (`module.timeout`), wrote nothing and can be repeated. A portion of the preparation reads
the whole list and all assets again, at most 16 MiB and 8 MiB, and builds at most 25 mails,
starting no further one once 4 seconds have passed since the call began.

There are no measured times for this version yet.

### Known limits of this version

- Module code has no transaction of its own over several calls yet. The preparation and the
  hand-over therefore run portion by portion, each portion one order: prepared mails are visible
  at `mail` before the preparation is complete, and a hand-over stopped in the middle keeps the
  portions already handed over.
- Module code cannot yet report a failure to the kernel itself. A step that fails for good
  answers an error with `params.final`; the drone passes it on.
- The numbers of a mailing are counted by paging through its mails.
- At the end of every portion of the preparation the module reads all mails and rows of the
  mailing made so far, to check one mail or row per line; this is not part of the 4 seconds of a
  portion and grows with the list, up to 5000 rows late in the largest one.
- The module requires a version of `mail` with `compose` of a finished message, `mail:SendOrder`
  and the campaign operations; the kernel does not check that version.

[developer/operations.md](developer/operations.md#known-limits-of-this-version) says what follows
from each.

## Decisions behind this state

The mails are built with the kernel's mail merge
([0001](decisions/0001-one-function-builds-every-mail.md)); only a person approves
([0002](decisions/0002-only-a-person-approves.md)); the module is a thin layer over `mail`
([0005](decisions/0005-a-thin-layer-over-mail.md)) and holds no credentials
([0007](decisions/0007-no-credentials-in-the-module.md)); the events of the provider left the
module ([0006](decisions/0006-provider-events-in-their-own-module.md)); SVG images are refused
([0012](decisions/0012-no-svg-images.md)); a list is taken in, not checked at the door
([0024](decisions/0024-a-list-is-taken-in-not-checked-at-the-door.md)); one step operation serves
the drone and the hand ([0022](decisions/0022-one-step-operation-for-drone-and-hand.md)).

New with 0.4.0: the state follows from subtypes
([0026](decisions/0026-the-state-follows-from-subtypes.md)); the prepared mails live at `mail`
and are handed over by an order on each mail
([0027](decisions/0027-prepared-mails-live-at-mail.md)); tasks come from an object hook and are
checked by a transaction hook
([0028](decisions/0028-tasks-from-an-object-hook-checked-by-a-transaction-hook.md)); stopping is
a subtype and the campaign operations of `mail`
([0029](decisions/0029-stopping-is-a-subtype.md)); a closed mailing is frozen
([0030](decisions/0030-a-closed-mailing-is-frozen.md)); the kernel counts failed work
([0031](decisions/0031-the-kernel-counts-failed-work.md)). They supersede the rows of the module's
own, the pointers, the generator, the hand-over in the approver's identity, the stop in two steps
and the rule that the module freezes nothing; [decisions/](decisions/README.md) marks each.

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
