# Types

All types live in the namespace `massmail:` and, unless a mailing names another room, in the
module's room `massmail`. The declaration is [`i3cm/types/massmail.ts`](../../i3cm/types/massmail.ts).
Attributes marked *(module)* are written only by the module's operations; the hook `checkMailing`
refuses them from anyone else.

The tables describe what is built. **Planned (next milestone)** notes name what is declared or
specified and not used yet; the whole planned interface is in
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
| `to`, `cc`, `bcc` | string[]? | Fixed recipients of every mail (Bcc only in the envelope). A mailing needs `to` or `toColumns` |
| `toColumns`, `ccColumns`, `bccColumns` | string[]? | Columns of the list that hold addresses (several per cell, separated by `,` or `;`, each bare or as `Name <address>`) |
| `skipColumn` | string? | A row with `nein`, `no`, `false` or `0` there is left out |
| `attachmentColumn` | string? | Column naming an asset (role `file`) to attach to that row's mail |
| `sesConfigurationSet` | string? | Adds the header `X-SES-MESSAGE-TAGS` with the tags `massmail-mailing` (the mailing) and `massmail-delivery` (the row) to every mail; the configuration set itself is chosen by `mail` |
| `redirectTo` | string? | Test mode: every mail goes to this one address, its subject marked `[TEST to …]`; the original recipients go into the header `X-Massmail-Original-Recipients` (at most 900 characters, cut at an address) |
| `maxMailSizeKb` | int? | Largest mail in KiB, 1 to 2048 (default 2048), counted as `mail` counts it, see [limits](../architecture.md#limits) |
| `fourEyes` | boolean? | The author may not approve; once on, it stays on |
| `status` | `draft` \| `rendering` \| `approved` \| `cancelled`, indexed *(module)* | See [architecture](../architecture.md#the-life-of-a-mailing) |
| `createdBy` | string *(module)* | Account that created the mailing |
| `columns`, `rows`, `skipped`, `listSha256` | *(module)* | The loaded list: its columns, rows used, rows skipped, SHA-256 |
| `renderedHash` | string *(module)* | Fingerprint of everything the built mails came from |
| `approvedBy`, `approvedAt` | *(module)* | Who approved, when |
| `dispatcher` | string? *(module)* | Reserved; nothing sets it yet. **Planned (next milestone):** the account of the person who approved, the only one that may hand the mails over; `mail:sendRendered` checks it |
| `sender`, `loaded`, `listOptions`, `handedSeq`, `handedAt`, `generator` | *(module)* | Declared, not written yet. **Planned (next milestone):** the sender address at approval, the rows loaded so far, the reading options of the list, the last row handed over and when, the generator that hands over |
| `mailbox` | reference to `mail:Mailbox` | The mailbox the mailing is sent from; the first of its `sendFrom`, `smtpAccount` and `account` that is set is the sender address, as `mail` takes it |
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

One row of the list and the check of its mail. It has no content: the message is written by the
`mail` module when the row is handed over. Created and written by the module only (profile
`keeper` of its carrier).

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `line`, `values` | int, JSON | Line in the list and the row (column → value) |
| `seq` | int, indexed | Order of the row: 1, 2, … in the order of the list; rows are checked and handed over in this order |
| `status` | indexed *(module)* | `pending` → `rendered` or `renderFailed`; `failed` when `mail` refused the row at the hand-over (planned) |
| `renderError`, `warnings` | string? | Why the check failed; what the check noticed |
| `subject`, `bytes` | | Subject and size of the checked mail, the size as `mail` counts it |
| `file` | string?, indexed | The per-row attachment (`attachmentColumn`), normalized |
| `partsHash` | string? | SHA-256 of the parts as checked: subject, recipients, HTML, text, images, attachments, headers |
| `error` | string? | Why `mail` refused the row at the hand-over (planned) |
| `mailing` | part of | The mailing |

The mail itself will be a `mail:Mail` of the `mail` module, which names the mailing in `campaign`
and the row in `campaignKey`.

## `massmail:Approval`

The confirmation that a mailing may be sent, created by `approve` in the approver's identity: the
right to create it is the right to approve. It refers to its mailing with a plain reference, not
as a part of it, so that rights on the mailing do not reach the approval. **Planned (next
milestone):** the hashes of the rows it approves (`rowHashes`) and a hook that checks them.

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `count` | int | Number of mails approved |
| `fingerprint` | string? | `renderedHash` at the time of approval |
| `at` | datetime | When |
| `mailing` | reference to `massmail:Mailing` | The mailing |

## Removed: `massmail:Event`

The type of the provider's reports is gone, with `recordEvent`, the profile `eventSink` and the
filters `bounced` and `complained`. The planned module `mail-ses` brings a type of its own,
`mail-ses:Event`, which refers to the `mail:Mail` instead of a row.
