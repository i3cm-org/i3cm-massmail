# Architecture

This page describes what is built first. The module is in the middle of a change to a thin layer
over the `mail` module: it no longer builds or sends messages itself, and the hand-over of the
approved mails to `mail` is not built yet, so **nothing is sent for now**. What is specified and
still to come is in [Next milestone](#next-milestone), what comes after that in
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
                    approve (a person) ──────┘  creates the Approval, mailing approved
                                             │
                    (planned) sendBatch ──► mail:sendRendered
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
   when every row is checked, none failed, nothing changed since and the caller names the number
   of mails. It stores a `massmail:Approval` in the caller's identity and sets the mailing to
   `approved`. With `fourEyes` on, the author of the mailing may not approve it. Nothing is
   queued.
6. **Hand over.** Planned: `sendBatch` hands the approved rows to `mail:sendRendered`
   ([Next milestone](#next-milestone)).
7. **Cancel.** `cancel` stops a mailing at any time; it writes only the status of the mailing.

[developer/walkthrough.md](developer/walkthrough.md) shows these steps as HTTP calls.

## Who writes what

The state of a mailing (`status`, `createdBy`, `renderedHash`, `checkedSeq`, `approvedBy`,
`approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`, `loaded`,
`listOptions`, `handedSeq`, `handedAt`, `generator`) is written by the module's operations: they
check the caller, then write as the module's carrier `system` with the profile `keeper`. A hook
(`checkMailing`) refuses every other write of these attributes, keeps `fourEyes` on once set,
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
right to approve); a hook that checks every approval against the state of its mailing is planned.

## Limits

| Limit | Value |
|---|---|
| Rows per mailing | 2000 |
| Size of the recipient list | 16 MiB |
| Rows created per `loadRecipients` | 40 |
| Rows checked per `renderBatch` | default and at most 25, at least 1; the call stops after about 2 seconds |
| Rows reset per call after a change | 50 |
| Size of one mail (`maxMailSizeKb`) | default and at most 2 MiB, counted as `mail` counts it: the base64 length of HTML, text, images and attachments |
| Recipients, images, attachments of one mail | 100, 100, 50 |
| Size of one asset | 16 MiB |
| Assets of a mailing or letterhead | 500 |

- **Time per call.** The kernel gives an order of module code 10 seconds (`module.timeout`) and
  aborts it as a whole after that; an aborted call wrote nothing and can be repeated. Every call
  writes at most 50 rows and the mailing: `loadRecipients` 40 rows, `renderBatch` 25, the reset
  50. `renderBatch` reads only the rows it checks; `approve` is the one operation that reads every
  row of a mailing.

## Next milestone

**Planned (next milestone):** specified, not built. It can still change until it is. The full
list of planned operations, parameters, errors and breaking changes is in
[developer/operations.md](developer/operations.md#planned-interface-next-milestone).

```text
createMailing ─► loadRecipients … ─► renderBatch … ─► approve (a person)
                                                       │  sets dispatcher = the approver,
                                                       │  creates a generator in the approver's identity
                                                       ▼
                              generator, once a minute: sendBatch ─► mail:sendRendered (a package)
                                                                         │
                                           mail module and its SMTP drone: queue, send, retry, keep
```

- **Sending through the `mail` module.** The module becomes a thin layer over `mail`: recipients,
  building checks and the approval stay here; every mail of an approved mailing is handed to
  `mail:sendRendered` as a `mail:Mail` in packages of at most 20 mails and 2 MiB, and `mail` sends
  it and keeps it. `mail` checks at every package that the mailing is approved and that the caller
  is its `dispatcher`. See [decisions/0005](decisions/0005-a-thin-layer-over-mail.md).
- **Handed over in the identity of the person who approved.** `approve` records the approver's
  account as `dispatcher` of the mailing and creates a generator (a schedule of the kernel) in
  that person's identity, which calls the new operation `sendBatch` once a minute until every row
  is handed over. No other account may hand over, and there is no profile for a sending account
  any more. The approver therefore needs, besides `massmail:approver`, the right to create mails
  in the room of the mailbox (`mail:importer` or `mail:clerk`); `approve` checks this first and
  refuses with `massmail.not_sender` otherwise. See
  [decisions/0008](decisions/0008-handed-over-in-the-approvers-identity.md).
- **Checked against the approval when handed over.** `sendBatch` builds each mail again and hands
  it over only when the hash kept at the row (`partsHash`) matches, so a letterhead or asset
  changed after the approval stops the mailing instead of reaching recipients. The approval also
  keeps hashes over the rows in blocks of 20 (`rowHashes`), against which every package is checked,
  and a hook (`checkApproval`) accepts only the approval `approve` creates. See
  [decisions/0010](decisions/0010-cross-check-at-hand-over.md).
- **Cancelling.** The first `cancel` only sets the mailing to `cancelled`, which stops every
  further hand-over at once; further calls of `cancel` (or the generator) cancel the mails already
  handed over through `mail:cancelCampaign`.
- **SES headers.** `X-SES-MESSAGE-TAGS` is built into every mail already (with
  `sesConfigurationSet`); the header `X-SES-CONFIGURATION-SET` goes with each package handed over.
- **Kernel and `mail`.** The milestone needs a `mail` module of the 0.12 line that provides
  `sendRendered` and `cancelCampaign`.

Built already on the way to it (described above and in the developer pages): the own sending
queue is gone ([0005](decisions/0005-a-thin-layer-over-mail.md)); the mails are built with the
kernel's mail merge ([0001](decisions/0001-one-function-builds-every-mail.md)); a row is no
longer a delivery but the row and the result of its check, with `partsHash`; the module freezes
nothing ([0011](decisions/0011-the-module-freezes-nothing.md)) and refuses SVG images
([0012](decisions/0012-no-svg-images.md)); the list is loaded in portions and its rows are fixed
([0014](decisions/0014-rows-are-fixed-once-loaded.md)); the SES events left the module, only the
reader is still in this repository ([0006](decisions/0006-provider-events-in-their-own-module.md)).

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
