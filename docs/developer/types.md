# Types

All types live in the namespace `massmail:` and, unless a mailing names another room, in the
module's room `massmail`. The declaration is [`i3cm/types/massmail.ts`](../../i3cm/types/massmail.ts).
Attributes marked *(module)* are written only by the module's operations; the hook `checkMailing`
refuses them from anyone else. Rows (`massmail:Delivery`) are written by the module only; the hook
`checkRow` refuses every create, change and delete of a row by anyone else.

The tables describe what is built.

## `massmail:Mailing`

One template sent to every row of a recipient list. Its content is the recipient list as taken in
by `loadRecipients`.
A mailing may also carry a `tasks:Task` part, written by the module only (see
[tasks](operations.md#tasks)); its values (`status`, `subject`, …) are the task's, not the
mailing's.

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
| `fromName` | string? | Display name of the sender; the address is the mailbox's. One line, no control characters, at most 2000 characters |
| `replyTo` | string[]? | Reply-To addresses, plain addresses only (as in the address columns, without `Name <…>`) |
| `to`, `cc`, `bcc` | string[]? | Fixed recipients of every mail (Bcc only in the envelope). A mailing needs `to` or `toColumns` |
| `toColumns`, `ccColumns`, `bccColumns` | string[]? | Columns of the list that hold addresses (several per cell, separated by `,` or `;`, each bare or as `Name <address>`). Cannot change while the list is being loaded |
| `skipColumn` | string? | A row with `nein`, `no`, `false` or `0` there is left out. Cannot change while the list is being loaded |
| `attachmentColumn` | string? | Column naming an asset (role `file`) to attach to that row's mail; rows naming the same file are numbered one after the other. Cannot change while the list is being loaded |
| `sesConfigurationSet` | string? | Adds the header `X-SES-MESSAGE-TAGS` with the tags `massmail-mailing` (the mailing) and `massmail-delivery` (the row) to every mail, and the header `X-SES-CONFIGURATION-SET` with this value to each package handed to `mail` |
| `redirectTo` | string? | Test mode: every mail goes to this one address, its subject marked `[TEST to …]`; the original recipients go into the header `X-Massmail-Original-Recipients` (at most 900 characters, cut at an address) |
| `maxMailSizeKb` | int? | Largest mail in KiB, 1 to 2048 (default 2048, also checked when changed), counted as `mail` counts it, see [limits](../architecture.md#limits) |
| `fourEyes` | boolean? | The author may not approve; once on, it stays on |
| `status` | `draft` \| `rendering` \| `approved` \| `cancelled`, indexed *(module)* | `rendering` is no longer written; it stays declared for drafts of 0.2.0, whose check went on in a loop. It counts as a draft everywhere, and every write of the module at such a mailing sets `draft` (`approve` takes it, `progress` shows it as `draft`, the hook `noteChange` writes `draft`); `approved` stays while and after the rows are handed over; see [architecture](../architecture.md#the-life-of-a-mailing) |
| `createdBy` | string *(module)* | Account that created the mailing; every create must name the caller here |
| `columns`, `rows`, `skipped`, `listSha256` | *(module)* | The list: its columns, rows used, rows skipped, and the SHA-256 of the content as the kernel names it when `loadRecipients` takes it in. While the list is [prepared](operations.md#preparing-a-list-in-portions), `columns`, `rows` and `skipped` stay empty until its first portion has read it |
| `loaded` | int? *(module)* | Rows created so far; the list is loaded completely when it equals `rows` |
| `listOptions` | string? *(module)* | JSON: the reading options `loadRecipients` took the list in with (`format`, `delimiter`, `sheet`, `filename`, `mediaType`), and, once the list is read, the column settings used then (`toColumns`, `ccColumns`, `bccColumns`, `skipColumn`, `attachmentColumn`); the following portions read the list with these |
| `renderedHash` | string *(module)* | Fingerprint of everything the built mails came from. Empty at a draft whose rows are loaded: not checked yet, or changed since the check (the hook `noteChange` empties it); `approve` refuses then (`massmail.changed`), `prepare` asks for a new check, and its first portion starts over |
| `checkedSeq` | int? *(module)* | Every row up to this `seq` is checked, every row after it is `pending`; the check of the preparation moves it |
| `approvedBy`, `approvedAt` | *(module)* | Who approved, when |
| `dispatcher` | string? *(module)* | Set by `approve`: the account of the person who approved, the only one that may hand the mails over (`sendBatch`); `mail:sendRendered` checks it |
| `sender` | string? *(module)* | Set by `approve`: the sender address of the mailbox at the approval; `sendBatch` hands nothing over while the mailbox gives another one |
| `handedSeq`, `handedAt` | int?, datetime? *(module)* | Every row up to `handedSeq` is handed over or failed (0 after `approve`); when the last package went. All rows are handed over when `handedSeq` is `rows` |
| `checkFailed` | int? *(module)* | Rows up to `checkedSeq` whose mail cannot be built (`renderFailed`); 0 when checking starts over. Missing on a mailing checked in part before the attribute existed, until the last row is checked |
| `failedRows` | int? *(module)* | Rows that failed when they were handed over (refused by `mail`, or given up with `giveUp`); missing counts as 0 |
| `failedAckAt` | datetime? *(module)* | When someone accepted the rows that failed at the hand-over (`acknowledge`); ends the task `rows_not_handed` |
| `handRestingSince` | datetime? *(module)* | Since when the mailing's generator was found resting; while set, the `dispatcher` has the task `handover_stopped`. Set by the [hourly check](operations.md#the-hourly-check-watch) when it finds the generator resting, cleared by it when the generator runs again or is gone, and by a `sendBatch` that moves the pointer |
| `taskDue` | `prepare_failed` \| `prepare_stalled` \| `check_needed` \| `rows_failed` \| `approve` \| `handover_stopped` \| `rows_not_handed`, indexed *(module)* | Only when the module is built to leave attaching its [task](operations.md#tasks) to the [hourly check](operations.md#the-hourly-check-watch): the task the mailing waits for, which the check attaches. The module as delivered attaches the task in the operation and never writes it |
| `generator` | string? *(module)* | Set by `approve` unless `autoSend` is `false`: the id of the generator that calls `sendBatch` once a minute in the approver's identity; cleared when the generator is removed (with the last row, or after a cancelled mailing has nothing left at `mail`). While it is set the mailing cannot be deleted |
| `mailbox` | reference to `mail:Mailbox` | The mailbox the mailing is sent from; the first of its `sendFrom`, `smtpAccount` and `account` that is set is the sender address, as `mail` takes it |
| `letterhead` | reference to `massmail:Letterhead`? | The frame of every mail |

## `massmail:Preparing`

The [preparation](operations.md#preparing-a-list-in-portions) of a mailing's list: a part attached
to the mailing (`@requires(Mailing)`) while the list is read, loaded and checked in portions, or
while the preparation is in its error state. `loadRecipients` attaches it to every list that does
not take its short way (more than 25 rows or 256 KiB), and in its error state to a small list with
a final error. The module alone attaches, writes and detaches it
(hook `checkPreparing`); the portion that checks the last row detaches it, and so do `cancel` and
the hourly check at a cancelled mailing. Its attributes start with `prepare` because the filters
of the type (`needsPrepare`, `readyToPrepare`, `preparing`) name them alone, and none may share
the name of an attribute of the mailing. The phase of the work follows from `rows`, `loaded` and
`checkedSeq` of the mailing. Whoever holds `reader`, and the drone's account with `preparer`, reads
it.

| Attribute | Type | Meaning |
|---|---|---|
| `prepareSince` | datetime, indexed *(module)* | Since when the preparation is open; set anew by every portion that works and by `prepare`. Older than 60 minutes without error state: the task `prepare_stalled` |
| `prepareTries` | int?, indexed *(module)* | Tries reported as failed in a row (`failPrepare`); a portion that works empties it |
| `prepareRetryAfter` | datetime?, indexed *(module)* | The earliest next try after a `retry`: now + 60 s × tries |
| `prepareError` | string? *(module)* | The last error, `<error_id>: <description>`, at most 2000 characters; it names line numbers and column names, never a value of the list |
| `prepareStatus` | `failed`?, indexed *(module)* | Empty while the preparation is worked through; `failed` in its error state (a final error of the list, `failPrepare` with `failed`, or the third try), with the task `prepare_failed` |

## `massmail:Letterhead`

The frame every mail of a mailing is put into. **Later milestone:** replaced by a letterhead object of the base that single mails and mailings share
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
`mail` module when the row is handed over. Rows are fixed once loaded: the hook `checkRow` lets
only the module's carrier create, change or delete a row, in every state of the mailing
(`massmail.module_only`). That is needed because a row is a part of its mailing, and on kernel
0.12 the rights on the mailing reach its rows. Deleting the mailing deletes its rows. A wrong
value in a row cannot be corrected; the way is a new mailing with a corrected list
([decisions/0014](../decisions/0014-rows-are-fixed-once-loaded.md)).

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `line`, `values` | int, JSON | Line in the list and the row (column → value; line breaks in a cell are kept) |
| `seq` | int, indexed | Order of the row, 1 to `rows` without gaps: rows naming no file first, then by the file they name, within that by line; rows are checked and handed over in this order |
| `status` | indexed *(module)* | `pending` → `rendered` or `renderFailed`; a row handed over stays `rendered`; `failed` when `mail` refused the row at the hand-over |
| `renderError`, `warnings` | string? | Why the check failed; what the check noticed |
| `subject`, `bytes` | | Subject and size of the checked mail, the size as `mail` counts it |
| `file` | string?, indexed | The per-row attachment (`attachmentColumn`), normalized |
| `partsHash` | string? | SHA-256 of the parts as checked: subject, recipients, HTML, text, images, attachments, headers |
| `error` | string? | Why `mail` refused the row at the hand-over: `<error_id>: <description>` |
| `mailing` | part of | The mailing |

The mail itself is a `mail:Mail` of the `mail` module, which names the mailing in `campaign` and
the row in `campaignKey`; the row keeps no reference to it. A row with `seq` up to the mailing's
`handedSeq` and status `rendered` is handed over.

## `massmail:Approval`

The confirmation that a mailing may be sent, created by `approve` in the approver's identity: the
right to create it is the right to approve. It refers to its mailing with a plain reference, not
as a part of it, so that rights on the mailing do not reach the approval. Only the module creates,
changes or deletes an approval: the hook `checkApproval` lets a new approval stand only together
with the state `approve` writes at its mailing, and there is one per mailing
([operations](operations.md#hooks)).

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `count` | int | Number of mails approved |
| `fingerprint` | string? | `renderedHash` at the time of approval |
| `at` | datetime | When; equal to the mailing's `approvedAt` |
| `rowHashes` | string[] | The rows approved, in blocks of 20 by `seq` (block j holds `seq` 20·(j−1)+1 to 20·j, the last one may be shorter): `rowHashes[j−1]` is the SHA-256 (hex) of the canonical JSON of the list `[seq, id, partsHash]` of the rows of block j in `seq` order. `sendBatch` compares every block a package comes from. The status of a row is not part of it |
| `mailing` | reference to `massmail:Mailing` | The mailing |

## Removed: `massmail:Event`

The type of the provider's reports is gone, with `recordEvent`, the profile `eventSink` and the
filters `bounced` and `complained`. The separate module `mail-ses` records the provider's reports
with a type of its own, which refers to the `mail:Mail` instead of a row.
