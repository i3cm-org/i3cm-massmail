# Architecture

This page describes what is on `main` first. What is specified for the next milestone but not
built is in [Next milestone](#next-milestone), what comes after that in
[Later milestones](#later-milestones).

## Parts

| Part | Where | What it does |
|---|---|---|
| Module declaration | [`i3cm/`](../i3cm) | Types, profiles, filters, operations and hooks in TypeScript, compiled to the kernel's catalog |
| Operations | [`ops/`](../ops) | Module code as a WebAssembly component (`ops/component`), the logic as a plain Rust crate (`ops/logic`) so it can be tested without a kernel |
| Mail pipeline | [`vendor/i3cm-text`](../vendor/i3cm-text) | A temporary copy of the kernel crate `i3cm-text` with an early form of its mail merge (feature `mail`): template, letterhead, HTML and text part |
| Event reader | [`crates/ses-events`](../crates/ses-events) | A drone: takes Amazon SES events from an SQS queue and records them with `massmail:recordEvent` |
| Sample | [`examples/club-invitation`](../examples/club-invitation) | A template, a letterhead and a list to try the module with |

The module depends on the kernel modules `base` (accounts) and `mail` (the mailbox a mailing is
sent from). It sends nothing itself and holds no credentials: sending is the job of a sending
drone, and the event reader only reads a queue.

Versions: the module is `0.1.0` and not released yet. `main` is built against kernel `v0.11.3`
(module interface `i3cm:module@0.7.0`).

## The life of a mailing

```text
createMailing ──► draft ──loadRecipients──► one Delivery per row (pending)
                    │
                    ├─ preview (any row, nothing stored)
                    │
                    └─ renderBatch … ──► every Delivery rendered (or renderFailed)
                                             │
                    approve (a person) ──────┘  creates the Approval, queues the deliveries
                                             │
              sending drone: sendJob ──► SMTP ──► sent (sent / failed / retry)
                                             │
              event reader: SQS ──► recordEvent ──► Event, Delivery.outcome
```

1. **Create.** `createMailing` stores the template (subject, body in Markdown, HTML or text,
   placeholders `{{ column }}`, see [developer/templates.md](developer/templates.md)), the mailbox
   it is sent from, optionally a letterhead and the recipient settings. It checks the template and
   the sender address first and returns the columns the template uses.
2. **Load the list.** `loadRecipients` reads an uploaded list (CSV, XLSX, ODS or JSON, at most
   2000 rows and 16 MiB), checks that every column the template and the settings name exists and
   that every row has valid addresses, stores the list as the content of the mailing and creates one
   `massmail:Delivery` per row. A list with a bad row is refused as a whole; the error names the
   lines.
3. **Build.** `renderBatch` builds the mails in batches (default 50, at most 150 per call): the
   template filled from the row and escaped for its format, framed by the letterhead, with images,
   stylesheets and fonts embedded, and attachments added. Every mail is stored at its delivery
   (`message/rfc822`). A mail over the size limit of the mailing fails at its row. The mailing keeps
   a fingerprint (`renderedHash`) of everything the mails were built from; when any of it changes,
   the next batch starts over.
4. **Preview.** `preview` builds the mail of one row and returns it without storing anything.
5. **Approve.** `approve` is given by a person, never by an agent or a drone. It is accepted only
   when every row is built, none failed, nothing changed since and the caller names the number of
   mails. It stores a `massmail:Approval` in the caller's identity and queues the deliveries. With
   `fourEyes` on, the author of the mailing may not approve it.
6. **Send.** A sending drone takes queued deliveries (filter `readyToSend`), fetches each mail with
   `sendJob` and reports the result with `sent`. A `retry` report keeps the delivery queued until
   `retryAfter`; the module sets no upper limit on retries, the drone decides when to report
   `failed`.
7. **Events.** The event reader records what Amazon SES reports later (delivery, bounce, complaint
   and more) as `massmail:Event` and sets the delivery's `outcome`.
8. **Cancel.** `cancel` stops a mailing at any time; deliveries not yet sent become `cancelled`.

[developer/walkthrough.md](developer/walkthrough.md) shows these steps as HTTP calls.

## Who writes what

The state of a mailing (`status`, `createdBy`, `renderedHash`, `approvedBy`, `approvedAt`,
`dispatcher`, `columns`, `rows`, `skipped`, `listSha256`) and all deliveries, events and the
queueing are written by the module's operations: they check the caller, then write as the
module's carrier `system`. A hook (`checkMailing`) refuses every other write of these attributes,
keeps `fourEyes` on once set, and refuses any change to an approved or cancelled mailing, its
mailbox or its letterhead. See [developer/operations.md](developer/operations.md#hooks) and
[decisions/0003](decisions/0003-the-module-owns-the-state.md).

Two profiles carry a write right of their own, which the operations use as the proof of who is
calling. Whoever holds them can also write past the operations:

- **`dispatcher`** may write a delivery while it is queued. `sent` asks for exactly this right
  before it records a report, but the right is not limited to `sent`: the holder can change any
  attribute of a queued delivery (also `rcpt` and `status`) and its content with an ordinary order.
  No hook guards deliveries.
- **`eventSink`** may create `massmail:Event` objects. `recordEvent` asks for this right, but the
  holder can also create events directly, without the checks of `recordEvent` (kind, one event per
  key, the delivery's `outcome`).

Give both profiles to the one drone account they are meant for and to nobody else
([tenant-admin](tenant-admin/README.md#profiles)). Both profiles go away with the next milestone.

## Limits

| Limit | Value |
|---|---|
| Rows per mailing | 2000 |
| Size of the recipient list | 16 MiB |
| Mails built per `renderBatch` | default 50, at most 150 |
| Deliveries queued or cancelled per call | 500 (call again until `left` is 0) |
| Size of one mail (`maxMailSizeKb`) | default 5 MiB; the attribute takes up to 40 MiB, in practice at most 16 MiB (see below) |
| Size of one asset | 16 MiB |
| Assets of a mailing or letterhead | 500 |

- **Size of a mail.** `maxMailSizeKb` accepts values up to 40960 (40 MiB, the message size limit of
  Amazon SES). Module code can hand at most 16 MiB of content to the kernel, though, and every
  built mail is stored that way. A mail above 16 MiB is therefore not refused at its row: the
  whole `renderBatch` call fails with the kernel's `module.content_too_large`. Keep
  `maxMailSizeKb` at 16384 or below. The same 16 MiB apply to every asset the module reads.
- **Time per call.** The kernel gives an order of module code 10 seconds (`module.timeout`) and
  aborts it as a whole after that. The batch sizes above were not sized against this limit:
  `loadRecipients` writes all rows in one order, `renderBatch` up to 150 mails with one upload
  each, `approve` and `cancel` up to 500 deliveries. Large lists and large batches can exceed the
  time; an aborted call wrote nothing and can be repeated, `renderBatch` with a smaller `limit`.
  The next milestone cuts every call to at most 50 rows.

## Next milestone

**Planned (next milestone):** specified, not yet on `main`. The interface below can still change
until it is built. The full list of planned operations, parameters, errors and breaking changes is
in [developer/operations.md](developer/operations.md#planned-interface-next-milestone).

```text
createMailing ─► loadRecipients … ─► renderBatch … ─► approve (a person)
                (40 rows per call)   (checks every      │  sets dispatcher = the approver,
                                      row, stores no     │  creates a generator in the approver's identity
                                      message)           ▼
                              generator, once a minute: sendBatch ─► mail:sendRendered (a package)
                                                                         │
                                           mail module and its SMTP drone: queue, send, retry, keep
```

- **Sending through the `mail` module.** The module becomes a thin layer over `mail`: recipients,
  building checks and the approval stay here; every mail of an approved mailing is handed to
  `mail:sendRendered` as a `mail:Mail` in packages of at most 50 mails and 2 MiB, and `mail` sends
  it and keeps it. The own queue (`sendJob`, `sent`, the filters `needsSend` and `readyToSend`, the
  profile `dispatcher`) goes away. `mail` checks at every package that the mailing is approved and
  that the caller is its `dispatcher`. See [decisions/0005](decisions/0005-a-thin-layer-over-mail.md).
- **Handed over in the identity of the person who approved.** `approve` records the approver's
  account as `dispatcher` of the mailing and creates a generator (a schedule of the kernel) in
  that person's identity, which calls the new operation `sendBatch` once a minute until every row
  is handed over. No other account may hand over, and there is no profile for a sending account
  any more. The approver therefore needs, besides `massmail:approver`, the right to create mails
  in the room of the mailbox (`mail:importer` or `mail:clerk`); `approve` checks this first and
  refuses with `massmail.not_sender` otherwise. See
  [decisions/0008](decisions/0008-handed-over-in-the-approvers-identity.md).
- **One function to build a mail.** The mails are built by the kernel's mail merge in the crate
  `i3cm-text` (feature `merge`, which fills the template per row and builds on `compose`, the
  function that builds the mails of the `mail` module), instead of the early form of that code
  copied into [`vendor/`](../vendor). The copy and the module's own MIME code go away; the finished
  message is written by `mail`. See [decisions/0001](decisions/0001-one-function-builds-every-mail.md).
- **Built when handed over, checked against the approval.** `renderBatch` no longer stores a
  message; it checks every row and keeps a hash of the parts it built (`partsHash`). `sendBatch`
  builds each mail again and hands it over only when the hash matches, so a letterhead or asset
  changed after the approval stops the mailing instead of reaching recipients. See
  [decisions/0010](decisions/0010-cross-check-at-hand-over.md).
- **A row is no longer a delivery.** `massmail:Delivery` keeps the row and the result of the check
  before the approval; message, sending state, retries and the drone's report live at the
  `mail:Mail` only. The mail names its mailing (`campaign`) and its row (`campaignKey`).
- **Cancelling.** The first `cancel` only sets the mailing to `cancelled`, which stops every
  further hand-over at once; further calls of `cancel` (or the generator) cancel the mails already
  handed over through `mail:cancelCampaign`.
- **Smaller calls.** Every call writes at most 50 rows and the mailing: `loadRecipients` 40 rows
  per call, `renderBatch` 25 (at most 50), `sendBatch` 20 (at most 50). A mail is at most 2 MiB.
- **Nothing frozen, no SVG.** The module freezes none of its objects
  ([decisions/0011](decisions/0011-the-module-freezes-nothing.md)); SVG images are refused at
  their row ([decisions/0012](decisions/0012-no-svg-images.md)).
- **No SES events in this module.** `massmail:Event`, `recordEvent`, the profile `eventSink`, the
  delivery's `outcome`, the filters `bounced` and `complained` and the event reader leave the
  module. `massmail` keeps only the two SES headers it puts into every mail of a mailing with
  `sesConfigurationSet`.
- **Kernel and `mail`.** The milestone needs kernel 0.12 and a `mail` module of the 0.12 line that
  provides `sendRendered` and `cancelCampaign`.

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
