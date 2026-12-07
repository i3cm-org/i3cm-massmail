# Architecture

## Parts

| Part | Where | What it does |
|---|---|---|
| Module declaration | [`i3cm/`](../i3cm) | Types, profiles, filters, operations and hooks in TypeScript, compiled to the kernel's catalog |
| Operations | [`ops/`](../ops) | Module code as a WebAssembly component (`ops/component`), the logic as a plain Rust crate (`ops/logic`) so it can be tested without a kernel |
| Event reader | [`crates/ses-events`](../crates/ses-events) | A drone: takes Amazon SES events from an SQS queue and records them with `massmail:recordEvent` |
| Sample | [`examples/club-invitation`](../examples/club-invitation) | A template, a letterhead and a list to try the module with |

The module depends on the kernel modules `base` (accounts) and `mail` (the mailbox a mailing is
sent from). It sends nothing itself and holds no credentials: sending is the job of a sending
drone, and the event reader only reads a queue.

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
   placeholders `{{ column }}`), the mailbox it is sent from, optionally a letterhead and the
   recipient settings. It checks the template and the sender address first and returns the
   columns the template uses.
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
   `retryAfter`.
7. **Events.** The event reader records what Amazon SES reports later (delivery, bounce, complaint
   and more) as `massmail:Event` and sets the delivery's `outcome`.
8. **Cancel.** `cancel` stops a mailing at any time; deliveries not yet sent become `cancelled`.

## Who writes what

The state of a mailing (`status`, `createdBy`, `renderedHash`, `approvedBy`, `approvedAt`,
`dispatcher`, `columns`, `rows`, `skipped`, `listSha256`) and all deliveries, events and the
queueing are written by the module only: the operations check the caller, then write as the
module's carrier `system`. A hook (`checkMailing`) refuses every other write of these attributes,
keeps `fourEyes` on once set, and refuses any change to an approved or cancelled mailing, its
mailbox or its letterhead. See [developer/operations.md](developer/operations.md#hooks) and
[decisions/0003](decisions/0003-the-module-owns-the-state.md).

## Limits

| Limit | Value |
|---|---|
| Rows per mailing | 2000 |
| Size of the recipient list | 16 MiB |
| Mails built per `renderBatch` | default 50, at most 150 |
| Deliveries queued or cancelled per call | 500 (call again until `left` is 0) |
| Size of one mail (`maxMailSizeKb`) | default 5 MiB, at most 40 MiB |
| Assets of a mailing or letterhead | 500 |

## Next milestone

**Planned** for the next milestone, specified and reviewed in the module's workshop and not yet on
`main`:

- **Sending through the `mail` module.** The module becomes a thin layer over `mail`: recipients,
  building checks and the approval stay here; every mail of an approved mailing is handed to
  `mail:sendRendered` as a `mail:Mail` in packages of at most 50 mails and 2 MB, and `mail` sends it
  and keeps it. The own queue (`sendJob`, `sent`, the filters `needsSend` and `readyToSend`, the
  profile `dispatcher`) goes away. `mail` checks at every package that the mailing is approved.
  Cancelling a mailing also cancels the mails already handed over (`mail:cancelCampaign`).
  See [decisions/0005](decisions/0005-a-thin-layer-over-mail.md).
- **One function to build a mail.** The mails are built by the kernel's `compose` function in the
  crate `i3cm-text`, the same that builds the mails of the `mail` module, instead of the early
  version of that code copied into [`vendor/`](../vendor). The copy goes away.
  See [decisions/0001](decisions/0001-one-function-builds-every-mail.md).
- **Built when handed over, checked against the approval.** Each row keeps a hash of the parts it
  was built from; at hand-over the mail is built again and must match, so a letterhead or asset
  changed after the approval stops the mailing instead of reaching recipients.
- **The letterhead in `mail`.** `massmail:Letterhead` becomes the letterhead object of the `mail`
  module, shared by single mails and mailings.
- **SES events in a module of their own.** `massmail:Event`, `recordEvent`, the profile
  `eventSink`, the delivery's `outcome` and the event reader move into the module `mail-ses`,
  which links each event to its `mail:Mail`. See
  [decisions/0006](decisions/0006-provider-events-in-their-own-module.md).
