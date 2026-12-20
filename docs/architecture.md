# Architecture

This page describes what is built first. The module is a thin layer over the `mail` module: it
does not write or send messages itself, it hands the approved mails to `mail` in packages, and
`mail` queues and sends them. What is specified and still to come (the module `mail-ses`) is in
[Next milestone](#next-milestone), what comes after that in
[Later milestones](#later-milestones).

## Parts

| Part | Where | What it does |
|---|---|---|
| Module declaration | [`i3cm/`](../i3cm) | Types, profiles, filters, operations and hooks in TypeScript, compiled to the kernel's catalog |
| Operations | [`ops/`](../ops) | Module code as a WebAssembly component (`ops/component`), the logic as a plain Rust crate (`ops/logic`) so it can be tested without a kernel, against a fake kernel (`ops/logic/src/fake.rs`) |
| Mail merge | kernel crate `i3cm-text`, feature `merge` | Fills the template per row, frames it with the letterhead and returns the HTML part, the text part and the inline images; the same code builds the mails of the `mail` module |
| Event reader | [`crates/ses-events`](../crates/ses-events) | A drone that took Amazon SES events from an SQS queue and recorded them with `massmail:recordEvent`. That operation is gone; the reader is kept only as the starting point of the planned module `mail-ses` and does not work against this module any more |
| Sample | [`examples/club-invitation`](../examples/club-invitation) | A template, a letterhead and a list to try the module with |
| CI stand-in | [`ci/mail`](../ci/mail) | The types of the `mail` module this module refers to, for the type check in CI only, until `mail` is published |

The module depends on the kernel modules `base` (accounts) and `mail` (the mailbox a mailing is
sent from). It sends nothing itself and holds no credentials.

Versions: this state of the module is `0.2.0` and not released yet; `0.1.0` was the version with
its own sending queue and the SES events. It is built against kernel 0.12 (pinned to a commit
until 0.12 is tagged) and needs it: the profiles say whom they are for (`assign`), and on 0.12 the
rights of a mailing reach its rows, which the hook `checkRow` answers.

## The life of a mailing

```text
createMailing ──► draft ──loadRecipients … (40 rows per call)──► one Delivery per row (pending, numbered seq)
                    │
                    ├─ preview (any row, nothing stored)
                    │
                    └─ renderBatch … ──► every row checked (rendered or renderFailed); status rendering until then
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
2. **Load the list.** `loadRecipients` reads an uploaded list (CSV, XLSX, ODS or JSON, at most
   2000 rows and 16 MiB), checks that every column the template and the settings name exists and
   that every row has valid addresses, and stores the list as the content of the mailing. It then
   creates one `massmail:Delivery` per row, at most 40 per call; the caller repeats the call until
   `left` is 0. The rows are numbered `seq`: rows that name no per-row file first, then by the file
   they name, within that by line, so that rows with the same file follow each other. The first
   call keeps the reading options and the column settings (`listOptions`); the following calls
   read the stored list with them, and these columns cannot change until the list is loaded. A
   list with a bad row is refused as a whole; the error names the lines.
3. **Check.** `renderBatch` checks the rows in `seq` order, at most 25 per call, and moves the
   pointer `checkedSeq` behind them: it reads only those rows, builds each as one entry for `mail`
   (subject, recipients, HTML and text part, inline images, attachments, headers), checks it
   against the rules of `mail` and keeps the subject, the size and a hash of the parts
   (`partsHash`) at the row. It stores **no message**: the message will be written by `mail`. A
   row that `mail` would refuse fails at its row (`renderFailed`). While rows are left to check
   the mailing is `rendering`, then `draft` again. The mailing keeps a fingerprint
   (`renderedHash`) of everything the mails are built from, the sender address included; when any
   of it changes, the next calls first set the checked rows back to `pending`, at most 50 per
   call from the pointer down, before they check again.
4. **Preview.** `preview` builds the entry of one row and returns its parts and size without
   storing anything.
5. **Approve.** `approve` is given by a person, never by an agent or a drone. It is accepted only
   when the list is loaded, every row is there and checked, none failed, nothing changed since and
   the caller names the number of mails; the caller must also be allowed to create mails in the
   room of the mailbox (`massmail.not_sender`). It stores a `massmail:Approval` in the caller's
   identity, with the fingerprint of the mailing and one hash per block of 20 rows (`rowHashes`),
   and sets the mailing to `approved`, with the caller as `dispatcher` and the sender address of
   the moment. With `fourEyes` on, the author of the mailing may not approve it (the account in
   `createdBy` and the account the kernel records as its creator), and a mailing that names no
   author is not approved. Unless `autoSend` is `false`, it also creates a generator of the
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
   `mail`, so it always succeeds: nothing more is handed over, and mails already queued at `mail`
   no longer move into its send window. Every further call (and every run of the generator)
   cancels up to 50 of those mails at `mail` with `mail:cancelCampaign`, until `more` is false;
   that last call removes the generator, also a resting one. A mailing that names a generator is
   not deleted.
   See [decisions/0019](decisions/0019-stopping-in-two-steps.md).

[developer/walkthrough.md](developer/walkthrough.md) shows these steps as HTTP calls.

## Who writes what

The state of a mailing (`status`, `createdBy`, `renderedHash`, `checkedSeq`, `approvedBy`,
`approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`, `loaded`,
`listOptions`, `handedSeq`, `handedAt`, `generator`) is written by the module's operations: they
check the caller, then write as the module's carrier `system` with the profile `keeper`. A hook
(`checkMailing`) refuses every other write of these attributes, under whatever type key an
operation gives them (the kernel files a value under the type that defines it, a subtype's key
included), demands `createdBy` of the caller on every create, keeps `fourEyes` on once set,
keeps the columns the rows depend on while the list is being loaded (`massmail.loading`), and
refuses any change to an approved or cancelled mailing, its mailbox or its letterhead.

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
| Rows created per `loadRecipients` | 40 |
| Rows checked per `renderBatch` | default and at most 25, at least 1; the call stops after about 2 seconds |
| Rows reset per call after a change | 50 |
| Rows handed over per `sendBatch` | default and at most 20, at least 1; at most 2 MiB, one per-row file per package; the call stops building after about 2 seconds |
| Runs of the generator | one per minute, one package each: 20 rows a minute; one mail a minute when every row names its own file |
| Mails cancelled at `mail` per further `cancel` | 50 |
| Size of one mail (`maxMailSizeKb`) | default and at most 2 MiB, counted as `mail` counts it: the base64 length of HTML, text, images and attachments |
| Recipients, images, attachments of one mail | 100, 100, 50 |
| Size of one asset | 16 MiB |
| Assets of a mailing or letterhead | 500 |
| Bytes of the assets (roles `asset` and `attachment`) of a mailing and its letterhead together | 8 MiB |

- **Time per call.** The kernel gives an order of module code 10 seconds (`module.timeout`) and
  aborts it as a whole after that; an aborted call wrote nothing and can be repeated. Every call
  writes at most 50 rows and the mailing: `loadRecipients` 40 rows, `renderBatch` 25, the reset
  50, `sendBatch` the rows `mail` refused (at most 20). `renderBatch` reads only the rows it
  checks, `sendBatch` the blocks of 20 its package lies in (at most 40 rows); `approve` is the one
  operation that reads every row of a mailing. Every call that builds mails reads all assets
  again, at most 8 MiB, and the per-row file of its package, at most one mail's size; so the work
  before the first mail of a call is bounded, and every call builds at least one.

## Decisions behind this state

The own sending queue is gone, and the approved mails are handed to `mail:sendRendered` in
packages ([0005](decisions/0005-a-thin-layer-over-mail.md)), in the identity of the person who
approved ([0008](decisions/0008-handed-over-in-the-approvers-identity.md)), by a generator in
that identity ([0018](decisions/0018-a-generator-hands-over.md)), each checked against the
approval when it is handed over ([0010](decisions/0010-cross-check-at-hand-over.md),
[0016](decisions/0016-the-approval-fingerprints-the-rows.md)) and moved by a pointer
([0017](decisions/0017-handing-over-moves-by-a-pointer.md)); a mailing is stopped in two steps
([0019](decisions/0019-stopping-in-two-steps.md)); the mails are built with the kernel's mail
merge ([0001](decisions/0001-one-function-builds-every-mail.md)); a row is no longer a delivery
but the row and the result of its check, with `partsHash`; the module freezes nothing
([0011](decisions/0011-the-module-freezes-nothing.md)) and refuses SVG images
([0012](decisions/0012-no-svg-images.md)); the list is loaded in portions and its rows are fixed
([0014](decisions/0014-rows-are-fixed-once-loaded.md)); the SES events left the module, only the
reader is still in this repository ([0006](decisions/0006-provider-events-in-their-own-module.md)).
The header `X-SES-MESSAGE-TAGS` is built into every mail (with `sesConfigurationSet`), and
`X-SES-CONFIGURATION-SET` goes with each package.

## Next milestone

### The module `mail-ses`

**Planned:** a new module of its own, in its own repository, built from scratch on kernel 0.12. It
is not this module's event code moved elsewhere; only the parsing of SES messages in
[`crates/ses-events`](../crates/ses-events) is the starting point of its drone. As specified:

- **Type.** `mail-ses:Event` is an object of its own that names the `mail:Mail` it concerns by id.
  It is not a part of the mail and writes nothing at the mail, so a sent mail stays unchanged. The
  outcome (`delivered`, `bounced`, `complained`) is an attribute of the event; what holds for a
  mail is the strongest of its events.
- **Operation.** `mail-ses:recordEvents` records up to 10 reports per call. The right to record is
  checked at the module's room, not at an object named by the report, so an unknown mail is never
  a rights error (see the known problem in [developer/ses-events.md](developer/ses-events.md)).
  The event key is built from the report itself and is unique in the kernel, which makes "once
  per report" atomic.
- **Matching.** A report is matched to its mail by the SES tags `massmail-mailing` and
  `massmail-delivery`, which equal `campaign` and `campaignKey` of the mail; the recipients of the
  report must be recipients of that mail. A report without a matching mail is not recorded.
- **Drone.** `i3cm-mail-ses` reads the SQS queue, uses the kernel's client library for drones and
  reads its AWS keys from a file given by path.
- **Independence.** `massmail` does not require `mail-ses` and never calls it; `mail-ses` works for
  every mail sent through SES, not only for mailings. See
  [decisions/0006](decisions/0006-provider-events-in-their-own-module.md).

## Later milestones

Decided in direction, neither specified in detail nor scheduled for the next milestone:

- **The letterhead as an object of the base.** The letterhead becomes an object next to the mail
  object, shared by single mails, drafts and mailings. In the next milestone
  `massmail:Letterhead` and its assets stay as they are. See
  [decisions/0009](decisions/0009-the-letterhead-is-an-object-of-the-base.md).
- **Suppression list.** The module keeps no list of addresses that must not be written to again,
  and nothing holds a mailing back because an address bounced or complained before. Where such a
  list belongs is open. See [decisions/0013](decisions/0013-no-suppression-list-yet.md).
- **Pages in the web interface.** The module is used through its operations; it declares no pages
  of its own.
