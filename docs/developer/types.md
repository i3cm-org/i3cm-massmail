# Types

All types live in the namespace `massmail:`. The objects of a mailing live in the module's room
`massmail` unless a mailing names another room; `massmail:Recipient` hangs at mails of the module
`mail`, in the room of their mailbox; a `massmail:Row` lies in the room of its mailing. The
declaration is
[`i3cm/types/massmail.ts`](../../i3cm/types/massmail.ts).

The state of a mailing is no attribute. It follows from the **subtypes** attached to the mailing
(`@requires(Mailing)`): `Preparing`, `Prepared`, `Discarding`, `Approved`, `HandOver`, `Stopping`
and `Closed`. [operations.md](operations.md#the-state-of-a-mailing) has the table of states. The
subtypes are written by the module only (hook `checkModuleOnly`), with a few exceptions named at
each.

**Cloning** (see [operations.md](operations.md#cloning)): a clone of a mailing is a draft. It
takes over the template and the settings, the mailbox, the letterhead and the assets (parts,
cloned along); it leaves out the list (`list` is `@noClone`), every subtype of the state (`@noClone`), the link of
`Approved` to its approval, the rows without a mail and the rows of version 0.3.0 and earlier
(`@notClonable`, left out as parts), and the attributes of version 0.3.0 and earlier.
The cloned assets belong to the clone (`ownerId` is set anew), and so do those of a cloned
letterhead. `massmail:RecipientList`, `massmail:Progress`, `massmail:Approval` and
`massmail:Recipient` cannot be cloned (`@notClonable`): a mail carrying `massmail:Recipient` is
refused when it is cloned itself (`object.no_clone`) and left out when it is a part of another
object's clone, so a prepared mail never becomes a mail outside the approval of its mailing. A
mailing that carries content (such as the list of version 0.3.0 and earlier) is not cloned.

| Type | What it is |
|---|---|
| [`massmail:Mailing`](#massmailmailing) | The template, the settings, the mailbox, the letterhead and the list |
| [`massmail:RecipientList`](#massmailrecipientlist) | A recipient list as taken in |
| [`massmail:Letterhead`](#massmailletterhead), [`massmail:Asset`](#massmailasset) | The frame of the mails and the files they use |
| [`massmail:Preparing`](#massmailpreparing), [`Prepared`](#massmailprepared), [`Discarding`](#massmaildiscarding) | Subtypes: the preparation, its result, and its removal |
| [`massmail:Approval`](#massmailapproval), [`Approved`](#massmailapproved), [`HandOver`](#massmailhandover) | The approval of a person, and the subtypes of an approved mailing |
| [`massmail:Stopping`](#massmailstopping), [`Closed`](#massmailclosed) | Subtypes: a stop, and the close |
| [`massmail:Progress`](#massmailprogress) | The progress of the last work on a mailing |
| [`massmail:Recipient`](#massmailrecipient) | Subtype of a `mail:Mail`: the row the mail was made from |
| [`massmail:Row`](#massmailrow) | A row of the list that became no mail: left out, or not built |
| [`massmail:Delivery`](#massmaildelivery-deprecated) | Deprecated: a row of version 0.3.0 and earlier |

## `massmail:Mailing`

One template sent to every row of a recipient list. A mailing may also carry a `tasks:Task` part,
written by the module (see [tasks](operations.md#tasks)); its values (`status`, `subject`, …) are
the task's, not the mailing's.

The template, the mailbox, the letterhead and the list change in a draft, after a failed
preparation, and in a prepared mailing not yet approved (which then counts as changed); not while
it is prepared or discarded, and never once it is approved (hook `checkMailing`).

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
| `toColumns`, `ccColumns`, `bccColumns` | string[]? | Columns of the list that hold addresses (several per cell, separated by `,` or `;`, each bare or as `Name <address>`) |
| `skipColumn` | string? | A row with `nein`, `no`, `false` or `0` there is left out: it becomes no mail but a `massmail:Row` with `skipped: "column"` (`unskip` takes it in) |
| `attachmentColumn` | string? | Column naming an asset (role `file`) to attach to that row's mail |
| `sesConfigurationSet` | string? | Adds to every mail the header `X-SES-CONFIGURATION-SET` with this value and the header `X-SES-MESSAGE-TAGS` with the tags `massmail-mailing` (the id of the mailing) and `massmail-delivery` (the line of the row) |
| `redirectTo` | string? | Test mode: every mail goes to this one address, its subject marked `[TEST to …]`; the original recipients go into the header `X-Massmail-Original-Recipients` (at most 900 characters, cut at an address) |
| `maxMailSizeKb` | int? | Largest mail in KiB, 1 to 2048 (default 2048, also checked when changed), counted as `mail` counts it, see [limits](../architecture.md#limits) |
| `fourEyes` | boolean? | The author may not approve; once on, it stays on |
| `mailbox` | reference to `mail:Mailbox` | The mailbox the mailing is sent from; the first of its `sendFrom`, `smtpAccount` and `account` that is set is the sender address |
| `letterhead` | reference to `massmail:Letterhead`? | The frame of every mail |
| `list` | reference to `massmail:RecipientList`? | The recipient list, set by `acceptList` |

`upgradeWaiting`, `upgradeWaitingAt`: why the upgrade left a mailing of an older version waiting
(something of it could still go out at `mail`) and when it last tried; written by the module
only, emptied when the mailing is brought over.

**Deprecated**, kept for mailings of version 0.3.0 and earlier only: `status`, `createdBy`,
`columns`, `rows`, `skipped`, `listSha256`, `renderedHash`, `checkedSeq`, `approvedBy`,
`approvedAt`, `sender`, `loaded`, `listOptions`, `handedSeq`, `handedAt`,
`generator`, `checkFailed`, `failedRows`, `failedAckAt`, `handRestingSince`, `taskDue`, and the
list kept as the mailing's content. The upgrade empties them at open mailings; frozen mailings
keep them as records, all but `status`, which the upgrade empties at every mailing (`mail` asks a
mailing that has a `status` for its approval when it sends). Only the module writes them
(`massmail.module_only`), and it never writes `status`. The author of a
mailing is the account the kernel records as its creator.

`dispatcher` (string) is the module's again: every preparation writes the account of the module's
carrier there. `mail` stores the mails of a campaign (`compose` with `campaign`) only for the
account the mailing names as its dispatcher. Only the module writes it.

## `massmail:RecipientList`

A recipient list as taken in by `acceptList`, with the file as its content. Created in the
caller's identity in the room of the mailing. Frozen when the mailing is approved; deleted with
its mailing, or when another list replaces it (then every other list taken in for the mailing
goes as well), each time only when nothing else live (another mailing, a document) points to it;
one still pointed to stays (also after its mailing is deleted, with `mailingId`).

| Attribute | Type | Meaning |
|---|---|---|
| `name` | string | The file name given, else `recipients` |
| `mailingId` | string, indexed | The mailing it was taken in for |
| `options` | string? | JSON: the options the list is read with: `format`, `delimiter`, `sheet`, `filename`, `mediaType` |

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
mailing or letterhead and the asset is linked to it. A clone does not take `ownerId` over: the
hook `onAssetCloned` sets it to the mailing or letterhead the cloned asset hangs at (the clone of
its whole, or the same whole for an asset cloned alone).

| Attribute | Type | Meaning |
|---|---|---|
| `ownerId` | string, indexed, not cloned | Id of the mailing or letterhead |
| `name` | string, indexed | The name the template uses (`logo.png`, `style.css`) or the value of the attachment column |
| `role` | `asset` \| `attachment` \| `file` | Used by the template (default), attached to every mail, or attached where the row names it |
| `mailing`, `letterhead` | part of | The owner |

## `massmail:Preparing`

Subtype of a mailing while its list is made into mails, portion by portion (`stepPrepare`). A
processing type of the kernel: three attempts, failure context `massmail`, failure type
`massmail:PreparingFailure`; not frozen. `acceptList` and `prepare` attach it, and so does a list
linked to a draft directly; the last portion detaches it. A writer of the mailing may detach it to
stop the preparation.

| Attribute | Type | Meaning |
|---|---|---|
| `since` | datetime | Since when |
| `done`, `total` | int? | Rows prepared so far, of how many; `total` is known after the first portion |
| `errorRows`, `skippedRows` | int? | Rows so far whose mail could not be built, and rows left out by the skip column (both become a `massmail:Row`) |
| `digest` | string? | The running fingerprint of the mails made |
| `portion`, `runBase` | int? | The portions written in all, and that number when the drone's current run started ([step contract](operations.md#the-step-contract)) |
| `tx` | string? | Stays empty |
| `listError` | string? | An error of the list as a whole, `<error_id>: <description>`, without anything of the list's content. While set, the mailing is `prepare_failed` and the filter `readyToPrepare` leaves it out |
| `input` | string? | The fingerprint of the inputs, taken with the first portion; `Prepared.input` gets it |

## `massmail:Prepared`

Subtype of a prepared mailing: every row of its list has a mail in the mailbox or is a
`massmail:Row`. `skip` and `unskip` write `skippedRows`, `errorRows` and `fingerprint` anew.

| Attribute | Type | Meaning |
|---|---|---|
| `at` | datetime | When the preparation ended |
| `total` | int | Rows of the list |
| `skippedRows` | int? | Rows left out, by the skip column or by `skip`. `total` less `skippedRows` is the number of mails to approve |
| `errorRows` | int? | Rows whose mail could not be built; above 0 the mailing is `checked_with_errors` |
| `input` | string | The fingerprint of the inputs the mails were made from (template, mailbox, letterhead, list, assets), as they were when the preparation started. When it differs from the inputs now, the mailing is `changed` |
| `fingerprint` | string | The fingerprint of the prepared mails and rows; the approval names it |

## `massmail:Discarding`

Subtype while the prepared mails are removed (`stepDiscard`). A processing type: three attempts,
failure type `massmail:DiscardingFailure`; not frozen. `discard` attaches it; a writer of the
mailing may attach it directly at a mailing that is not approved, with `then` and nothing else
(`massmail.module_only` otherwise). The module writes the other attributes.

| Attribute | Type | Meaning |
|---|---|---|
| `then` | `draft` \| `prepare` \| `delete` | What follows: a draft, a new preparation, or deleting the mailing |
| `since` | datetime? | Since when; written by the module |
| `phase` | `cancel` \| `release` \| `mails` \| `campaign` | The step reached: cancelling the campaign at `mail`, releasing mails still counted in the send window, deleting the mails, deleting the campaign |
| `portion`, `runBase`, `tx` | | As at `Preparing` |
| `mailboxes` | string[]? | The mailboxes worked, kept from the first step on: the one linked (if any) and every one an unfrozen mail of the campaign names |

## `massmail:Approval`

The confirmation that a mailing may be sent, created by `approve` in the approver's identity: the
right to create it is the right to approve, and its creator is the person who approved. It refers
to its mailing with a plain reference, not as a part of it, so its rights come from its room only
and it stays as a record when its mailing is deleted: if it is not frozen, the module unlinks its
`mailing` then (hook `onDeleted`), so it does not hold the mailing, and `mailingId` remains. Only the module creates, changes or deletes
an approval: the hook `checkApproval` lets a new one stand only together with the
`massmail:Approved` of its mailing that links to it.

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `count` | int | Number of mails approved |
| `fingerprint` | string? | The fingerprint of the prepared mails, as `massmail:Prepared` names it; the hand-over checks it |
| `at` | datetime | When |
| `mailing` | reference to `massmail:Mailing` | The mailing |
| `rowHashes` | string[]? | Deprecated (0.3.0 and earlier) |

## `massmail:Approved`

Subtype of an approved mailing. From here on the mailing does not change; it is only stopped,
resumed and ended.

| Attribute | Type | Meaning |
|---|---|---|
| `at` | datetime | Since when |
| `approval` | reference to `massmail:Approval` | The approval of a person |

## `massmail:HandOver`

Subtype while the mails of an approved mailing get their order to send (`stepHandOver`). A
processing type: three attempts, failure type `massmail:HandOverFailure`; not frozen. `approve`
attaches it, the last portion detaches it.

| Attribute | Type | Meaning |
|---|---|---|
| `since` | datetime | Since when |
| `after` | string? | The id of the last mail of the last portion |
| `done` | int? | Mails that have the order to send |
| `portion`, `runBase`, `tx` | | As at `Preparing` |

## `massmail:Stopping`

Subtype of a stopped mailing: its campaign at `mail` is paused. A processing type: three attempts,
failure type `massmail:StoppingFailure`; not frozen. The author and an approver attach it (`stop`
or directly) with `at` and `final` only, set `final`, and detach it while it is not `final`
(`resume` or directly).

| Attribute | Type | Meaning |
|---|---|---|
| `at` | datetime | Since when |
| `final` | boolean? | The mailing ends: the mails not yet sent are withdrawn (`stepCancel`), the mails never handed over are deleted, and the mailing is closed. Not undone |
| `unsent` | int? | The mails never handed over that ending deleted so far (counted in `Closed.mails`). Written by the module only |
| `after` | string? | Where deleting them goes on (a mail id). Written by the module only |

## `massmail:Closed`

Subtype of a closed mailing, with the numbers at the close. The mailing is frozen by the hourly
check once its author confirmed the closing task (`confirmClose`).

| Attribute | Type | Meaning |
|---|---|---|
| `at` | datetime | When |
| `reason` | `sent` \| `ended` | All mails are out, or the mailing was stopped for good |
| `mails` | int? | Mails of the mailing |
| `handed` | int? | Mails that carry or carried the order to send |
| `sent`, `failed`, `cancelled` | int? | By the outcome in the send log of `mail`: `sent`, `failed`, `withdrawn` |
| `skippedRows`, `errorRows` | int? | Rows without a mail (`massmail:Row`): left out, not built |
| `migrated` | boolean? | Closed by the upgrade from an older version |
| `closedAt`, `closedBy` | datetime?, string? | When the closing task was confirmed with `confirmClose`, and the id of the account that did it |

## `massmail:Progress`

An object of its own per mailing, outside the state: the progress of the last work, written with
every portion. Only the module writes it.

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `job` | `prepare` \| `discard` \| `handover` | The work |
| `done`, `total` | int, int? | How far |
| `at` | datetime | When the last portion was written |

## `massmail:Recipient`

Subtype of a `mail:Mail` (`@requires(Mail)`): the row of a list the mail was made from. The module
stores the finished message with `mail:compose` (`original`, `campaign` the id of the mailing,
`key` the line, the recipients as `to`, `cc` and `bcc`; `mail` keeps the line as the mail's
`campaignKey`) and attaches this part. Only a built mail carries it; a row that becomes no mail
is a [`massmail:Row`](#massmailrow). Only the module writes it (hook
`checkRecipient`); `mail` updates the rest of the mail (sending, cancelling) as before. The same hook lets `mail:SendOrder` be attached to such a mail only while its mailing is
approved (or, for a mailing of 0.3.0 or earlier, has `status` `approved`), whoever attaches it,
and nobody attach `mail:DepositOrder`.

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `line` | int, indexed | The line of the row in the list; one mail per line and mailing |
| `values` | string? | JSON: the values of the row, only the columns the mail uses |
| `partsHash` | string? | The fingerprint of everything the mail is made of |
| `warnings` | string? | JSON: what the build noticed |

The state of sending is at the mail itself: the order `mail:SendOrder` while it waits, and the
send log of `mail` afterwards. A prepared mail lies in no folder at `mail`; sending puts it into
the sent folder.

## `massmail:Row`

A row of the list that became no mail, in the room of its mailing and part of it
(`@partOf`): frozen and deleted with the mailing; discarding deletes it. Every line of a prepared
list is either a mail with `massmail:Recipient` or a `Row` (hook `checkDeliveries`). Only the
module writes it (hook `checkModuleOnly`); `reader` reads it, `progress` lists the first 100.

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `line` | int, indexed | The line of the row in the list |
| `values` | string? | JSON: the values of the row, only the columns a mail would use |
| `skipped` | string? | Why the row is left out: `column` (the skip column), or the reason given to `skip` (default `author`). Text, never a reference, so whatever the reason names stays deletable |
| `error` | string? | `<error_id>: <description>`: the mail could not be built. A row left out keeps its error |
| `mailing` | reference to `massmail:Mailing` | The mailing it is part of (back end `rowsWithoutMail`) |

## `massmail:Delivery` (deprecated)

A row of a mailing of version 0.3.0 and earlier: the row and the result of checking its mail. It
is no longer written. Frozen mailings of older versions keep their rows as records; the upgrade
deletes the rows of drafts.

| Attribute | Type | Meaning |
|---|---|---|
| `mailingId` | string, indexed | The mailing |
| `line`, `values` | int, JSON | Line in the list and the row |
| `seq` | int, indexed | Order of the row in the older version |
| `status` | indexed | `pending`, `rendered`, `renderFailed` or `failed` |
| `renderError`, `warnings`, `subject`, `bytes`, `file`, `partsHash`, `error` | | The result of the check and of the hand-over in the older version |
| `mailing` | part of | The mailing |

## Removed: `massmail:Event`

The type of the provider's reports is gone since 0.2.0. The separate module `mail-ses` records the
provider's reports with a type of its own, which refers to the `mail:Mail`.
