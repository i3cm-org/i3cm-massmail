# Types

All types live in the namespace `massmail:` and, unless a mailing names another room, in the
module's room `massmail`. The declaration is [`i3cm/types/massmail.ts`](../../i3cm/types/massmail.ts).
Attributes marked *(module)* are written only by the module's operations; the hook `checkMailing`
refuses them from anyone else.

The tables describe what is on `main`. **Planned (next milestone)** notes name what the next
milestone changes; the whole planned interface is in
[operations.md](operations.md#planned-interface-next-milestone).

## `massmail:Mailing`

One template sent to every row of a recipient list. Its content is the recipient list as loaded.

| Attribute | Type | Meaning |
|---|---|---|
| `name` | string, indexed | Name of the mailing |
| `subject`, `body` | string | The template: subject and body with placeholders `{{ column }}`, see [templates.md](templates.md) |
| `format` | `md` \| `html` \| `txt` | Format of `body` (default `md`) |
| `text` | string? | An own text part instead of the one derived from the HTML |
| `preheader` | string? | Hidden preview text at the top of the HTML part |
| `placeholders` | boolean? | Whether `body` and `text` are filled from the row (default on) |
| `images` | `embed` \| `link` | Images of the letterhead and body embedded in the mail (default) or linked |
| `parts` | `html` \| `text` | Send HTML with a text part (default) or text only |
| `textWidth` | int? | Line width of a derived text part |
| `fromName` | string? | Display name of the sender; the address is the mailbox's |
| `replyTo` | string[]? | Reply-To addresses |
| `onBehalfOf` | string? | Address put into `From` while the mailbox's address becomes `Sender`. **Planned (next milestone):** removed |
| `to`, `cc`, `bcc` | string[]? | Fixed recipients of every mail (Bcc only in the envelope). A mailing needs `to` or `toColumns` |
| `toColumns`, `ccColumns`, `bccColumns` | string[]? | Columns of the list that hold addresses (several per cell, separated by `;`) |
| `skipColumn` | string? | A row with `nein`, `no`, `false` or `0` there is left out |
| `attachmentColumn` | string? | Column naming an asset (role `file`) to attach to that row's mail |
| `sesConfigurationSet` | string? | Adds the Amazon SES headers: the configuration set and the tags `massmail-mailing` and `massmail-delivery` |
| `redirectTo` | string? | Test mode: every mail goes to this one address, its subject marked `[TEST to …]` |
| `maxMailSizeKb` | int? | Largest mail in KiB: default 5120, accepted up to 40960. Above 16384 (16 MiB) a mail cannot be stored and the whole `renderBatch` call fails, see [limits](../architecture.md#limits). **Planned (next milestone):** at most 2048 |
| `fourEyes` | boolean? | The author may not approve; once on, it stays on |
| `status` | `draft` \| `rendering` \| `approved` \| `cancelled`, indexed *(module)* | See [architecture](../architecture.md#the-life-of-a-mailing) |
| `createdBy` | string *(module)* | Account that created the mailing |
| `columns`, `rows`, `skipped`, `listSha256` | *(module)* | The loaded list: its columns, rows used, rows skipped, SHA-256 |
| `renderedHash` | string *(module)* | Fingerprint of everything the built mails came from |
| `approvedBy`, `approvedAt` | *(module)* | Who approved, when |
| `dispatcher` | string? *(module)* | Reserved; nothing sets it today. **Planned (next milestone):** the account of the person who approved, the only one that may hand the mails over; `mail:sendRendered` checks it |
| `mailbox` | reference to `mail:Mailbox` | The mailbox the mailing is sent from; its `smtpAccount`, else `account`, is the sender address |
| `letterhead` | reference to `massmail:Letterhead`? | The frame of every mail |

## `massmail:Letterhead`

The frame every mail of a mailing is put into. It stays as it is in the next milestone. **Later
milestone:** replaced by a letterhead object of the base that single mails and mailings share
([decisions/0009](../decisions/0009-the-letterhead-is-an-object-of-the-base.md)).

| Attribute | Type | Meaning |
|---|---|---|
| `name` | string, indexed | Name |
| `html` | string | A full HTML document with `{{ content }}` where the body goes; may use values of the row. Images, stylesheets and fonts it names are its assets |
| `txt` | string? | The same for the text part; without it the text part is derived from the HTML |
| `description` | string? | Free text |

## `massmail:Asset`

A file a mailing or letterhead uses, as content. It counts only when `ownerId` is the id of the
mailing or letterhead and the asset is linked to it.

| Attribute | Type | Meaning |
|---|---|---|
| `ownerId` | string, indexed | Id of the mailing or letterhead |
| `name` | string, indexed | The name the template uses (`logo.png`, `style.css`) or the value of the attachment column |
| `role` | `asset` \| `attachment` \| `file` | Used by the template (default), attached to every mail, or attached where the row names it |
| `mailing`, `letterhead` | part of | The owner |

## `massmail:Delivery`

One mail of a mailing: one row of the list. Its content is the built message (`message/rfc822`).
Created by the module only and written through its operations (the profile `dispatcher` is the
exception, see the `status` row).

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `line`, `values` | int, JSON | Line in the list and the row (column → value) |
| `rcpt` | string[] | Envelope recipients |
| `status` | indexed *(module)* | `pending` → `rendered` or `renderFailed` → `queued` → `sent` or `failed`; or `cancelled`. The profile `dispatcher` can write a queued delivery directly, see [who writes what](../architecture.md#who-writes-what) |
| `renderError`, `warnings` | string? | Why building failed; what building noticed |
| `messageId`, `subject`, `bytes` | | Of the built mail; the Message-ID stays the same on every `sendJob` |
| `queuedAt`, `retryAfter`, `sendAttempts`, `sendError`, `smtpResponse`, `sentAt` | | The sending drone's reports; `sendAttempts` counts them, without an upper limit |
| `outcome`, `outcomeAt` | `delivered` \| `bounced` \| `complained` | What the provider reported later; the strongest wins. **Planned (next milestone):** removed; the outcome is an attribute of the events of the module `mail-ses` |
| `mailing` | part of | The mailing |

**Planned (next milestone):** the object stays one per row of the list, under the same type name,
but is no longer a delivery. It loses its content and the sending attributes (`messageId`,
`queuedAt`, `retryAfter`, `sendAttempts`, `sendError`, `smtpResponse`, `sentAt`) and the statuses
`queued`, `sent` and `cancelled`; `failed` then means that the hand-over of the row failed. New
are `seq` (the order of the hand-over), `partsHash` (the hash of the parts checked before the
approval), `file` (the per-row attachment) and `error`. The mail itself is a `mail:Mail` of the
`mail` module, which names the mailing in `campaign` and the row in `campaignKey`. The mailing
gets `sender`, `loaded`, `listOptions`, `handedSeq`, `handedAt` and `generator`, all written by
the module only.

## `massmail:Approval`

The confirmation that a mailing may be sent, created by `approve` in the approver's identity: the
right to create it is the right to approve. **Planned (next milestone):** the approval becomes an
object with a plain reference to its mailing instead of a part of it, so that rights on the
mailing do not reach the approval.

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `count` | int | Number of mails approved |
| `fingerprint` | string? | `renderedHash` at the time of approval |
| `at` | datetime | When |
| `mailing` | part of | The mailing |

## `massmail:Event`

What the mail provider reported about a delivery (Amazon SES over SNS and SQS). Meant to be
created by `recordEvent` only; the profile `eventSink` carries a plain create right, so its holder
can also create events directly ([who writes what](../architecture.md#who-writes-what)).
**Planned (next milestone):** removed from this module. The new module `mail-ses` brings a type
of its own, `mail-ses:Event`, which refers to the `mail:Mail` instead of a delivery.

| Attribute | Type | Meaning |
|---|---|---|
| `deliveryId` | string, indexed | The delivery |
| `kind` | `delivery` \| `bounce` \| `complaint` \| `reject` \| `deliveryDelay` \| `send` \| `open` \| `click` \| `renderingFailure` | As SES names it |
| `eventKey` | string, indexed | Identifies the report; one report is recorded once. The event reader passes the SNS message id, with raw message delivery the SQS message id. Indexed, not unique: `recordEvent` looks for the key before it writes |
| `at` | datetime | When it happened |
| `subType`, `recipients`, `diagnostic`, `providerMessageId` | | Bounce or complaint type, the recipients concerned, the provider's text and message id |
| `delivery` | part of | The delivery |
