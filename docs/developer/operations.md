# Operations, hooks, filters and errors

The operations run in the caller's identity (`POST /v1/modules/massmail/ops/<op>` with a JSON
body). Steps marked *(system)* write as the module's carrier `system` after the operation checked
the caller. The declaration is [`i3cm/module.ts`](../../i3cm/module.ts), the code
[`ops/logic/src`](../../ops/logic/src). Files travel only through upload ids of the kernel: upload
first (`POST /v1/uploads`), then pass the handle.

## Operations

| Operation | Parameters | Result |
|---|---|---|
| `createMailing` | `name`, `mailbox` (id of a `mail:Mailbox`), `subject`, `body`; optional `letterhead`, `room`, and every template and recipient attribute of [`massmail:Mailing`](types.md#massmailmailing) | `{mailing, fields}`: the new mailing (`draft`) and the columns the template uses |
| `loadRecipients` | `id`, `upload`; optional `filename`, `mediaType`, `format` (`csv`, `xlsx`, `ods`, `json`; else from name and type), `delimiter`, `sheet` | `{mailing, rows, skipped, columns, fields}` *(system: the list as content, one delivery per row)* |
| `preview` | `id`, and `line` (of the list) or `row` (an object of column → value) | `{subject, html, text, eml, rcpt, bytes, warnings}`; nothing is stored |
| `renderBatch` | `id`; optional `limit` (default 50, at most 150) | `{mailing, rendered, failed, left}`; call until `left` is 0 *(system)* |
| `progress` | `id` | `{mailing, status, rows, deliveries}` with the number of deliveries per status |
| `approve` | `id`, `count` (the number of built mails the caller checked) | `{mailing, queued, left}`; creates the approval in the caller's identity, queues up to 500 deliveries per call *(system)*; call again until `left` is 0 |
| `cancel` | `id` | `{mailing, cancelled, left}`; the mailing and up to 500 unsent deliveries per call become `cancelled` *(system)* |
| `sendJob` | `id` of a queued delivery | `{eml, rcpt, mailbox, messageId}` for the sending drone (`eml` base64) |
| `sent` | `id`, `status` (`sent` or `done`, `failed`, `retry`); optional `at`, `error`, `smtpResponse` | `{delivery, status, sendAttempts}` *(system)* |
| `recordEvent` | `delivery`, `kind`, `eventKey`; optional `at`, `subType`, `recipients`, `diagnostic`, `messageId` | `{event, delivery, outcome}`, or `{event, delivery, duplicate: true}` for a report recorded before *(system)* |

Notes:

- **`loadRecipients`** works only on a `draft` that has no list yet; a second list needs a new
  mailing. A list with any unusable line is refused as a whole and the error names the lines
  (`massmail.bad_rows`).
- **`renderBatch`** starts over when anything the mails are built from changed since the last
  batch (template, letterhead, assets, list, mailbox).
- **`approve`** is accepted only from an account of a person (`base:PersonAccount`) who may
  create a `massmail:Approval`, and only when every row is built, none failed, the fingerprint is
  unchanged and `count` matches. With `fourEyes` the author is refused.
- **`sent`** is accepted only for a queued delivery the caller may write: the profile
  `dispatcher` grants write only on queued deliveries. A `retry` keeps the delivery queued and
  sets `retryAfter` from the module's clock, not the drone's.
- **`recordEvent`** needs the profile `eventSink`. The strongest outcome wins: `complained` over
  `bounced` over `delivered`; a permanent bounce and a reject count as `bounced`, a transient bounce
  sets no outcome.

**Planned** for the next milestone ([architecture](../architecture.md#next-milestone)): `sendJob`,
`sent` and the queueing in `approve` are replaced by a hand-over to `mail:sendRendered` in
packages; `recordEvent` moves to the module `mail-ses`.

## Hooks

| Type | On | Operation |
|---|---|---|
| `massmail:Mailing` | create, update; link and unlink of `mailbox` and `letterhead` | `checkMailing` (before) |

`checkMailing` lets the carrier `system` through. For everyone else: a new mailing is a `draft`
created by the caller; the state attributes (`status`, `createdBy`, `renderedHash`, `approvedBy`,
`approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`) cannot be written;
`fourEyes` cannot be switched off; an approved or cancelled mailing, its mailbox and its
letterhead cannot change (`massmail.mailing_fixed`).

## Filters

| Filter | Type | Selects |
|---|---|---|
| `needsSend` | `massmail:Delivery` | Queued deliveries; also the condition of the `dispatcher` write right |
| `readyToSend` | `massmail:Delivery` | Queued deliveries whose `retryAfter` is over (uses `now()`: poll it) |
| `renderFailed` | `massmail:Delivery` | Rows whose mail could not be built |
| `bounced`, `complained` | `massmail:Delivery` | Deliveries the provider reported as bounced or complained about |

## Errors

Every error has a code, a message and a `hint` that names the next step.

| HTTP | Codes |
|---|---|
| 400 | `massmail.bad_params` (a parameter is missing or wrong; `param` names it), `massmail.too_many_parts` (more than 500 assets) |
| 403 | `massmail.human_required` (only a person approves) |
| 404 | `massmail.not_a_mailing`, `massmail.not_a_delivery`, `massmail.not_readable`, `massmail.no_line`, `massmail.not_dispatcher`, `massmail.not_event_sink` |
| 409 | `massmail.not_draft`, `massmail.already_loaded`, `massmail.not_rendered`, `massmail.not_queued`, `massmail.changed`, `massmail.count_mismatch`, `massmail.not_approvable`, `massmail.four_eyes`, `massmail.cancelled`, `massmail.no_rows`, `massmail.render_failed_rows`, `massmail.mailing_fixed`, `massmail.not_approved` |
| 422 | `massmail.bad_list`, `massmail.bad_rows`, `massmail.missing_columns`, `massmail.bad_template`, `massmail.render_failed`, `massmail.too_large`, `massmail.too_many_rows`, `massmail.no_sender`, `massmail.bad_address`, `massmail.no_recipient` |

A refused right is the kernel's `rights.denied`.
