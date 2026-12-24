# 0027 — Prepared mails live at mail and are handed over by an order on each mail

- Status: accepted
- Date: 2026-12-24

## Context

Up to 0.3.0 the module kept a row per recipient (`massmail:Delivery`) with the result of a check, stored no message, and built every mail a second time when it handed the rows to `mail:sendRendered` in packages. That needed a hash per row to compare the two builds ([0010](0010-cross-check-at-hand-over.md)), fingerprints of blocks of rows in the approval ([0016](0016-the-approval-fingerprints-the-rows.md)), two pointers ([0015](0015-checking-moves-by-a-pointer.md), [0017](0017-handing-over-moves-by-a-pointer.md)), a generator in the approver's identity ([0018](0018-a-generator-hands-over.md)) and the approver's right to send at `mail` ([0008](0008-handed-over-in-the-approvers-identity.md)). What a person approved was a check, not the mail itself. The module `mail` now takes a finished message with `compose`, sends a mail when it carries the order `mail:SendOrder`, and knows campaigns.

## Decision

1. The preparation makes the mails. For every row of the list the module builds the finished message and creates a mail of `mail` with `mail:compose` in the mailbox of the mailing: `original` the message, `campaign` the id of the mailing, `campaignKey` the line of the row, no copy in the sent folder, no archive. `mail` does not build the message again.
2. The row is a subtype of that mail, `massmail:Recipient`: the mailing, the line, the values the mail uses, the fingerprint of its parts, warnings. The module keeps no rows of its own; `massmail:Delivery` is no longer written.
3. Every line of the list has exactly one mail. A row left out by the skip column and a row whose mail cannot be built get a placeholder mail without recipients, marked `skipped` or with its `error`, which is never handed over. A hook at the end of every order refuses a second mail for a line.
4. The list is an object of its own (`massmail:RecipientList`), linked from the mailing and frozen at the approval. A corrected list is a new list after the prepared mails are discarded; rows are not corrected one by one.
5. The preparation ends with `massmail:Prepared`: the numbers, the fingerprint of the inputs and the fingerprint of the prepared mails. The approval of a person names the latter and the number of mails.
6. The hand-over is an order on each mail: the module attaches `mail:SendOrder` to every valid mail, portion by portion, as its carrier, after checking that the approval fits the preparation. Sending, retrying and the send log belong to `mail`.
7. A hook lets nobody but the module write `massmail:Recipient` or attach `mail:SendOrder` to a mail of a mailing, only once the mailing is approved, and nobody an order to deposit such a mail in the archive.
8. There is no generator, no package, no dispatcher and no call of `mail:sendRendered`. The operations drone does the hand-over with a profile that reaches the hand-over subtype only.
9. Prepared mails are removed again by discarding: the campaign is cancelled at `mail`, the mails are deleted in portions, the campaign is deleted.

## Alternatives considered

- **Keep the rows and build again at hand-over:** two builds that must agree, and an approval of something that does not exist yet.
- **Keep the finished messages as content of the module's own rows:** a second store of mails beside `mail`, and still a copy at hand-over.
- **Hand over in the approver's identity:** the hand-over would stop when that person loses a right or is away, and the approver would need rights at `mail` that have nothing to do with approving.
- **No mail for a skipped or faulty row:** the lines of the list and the mails would no longer correspond one to one, and the numbers would need a second source.

## Consequences

What a person approves is what is sent: the message exists before the approval and is not built again. The approver needs only read on the mailbox. The module has less of its own: no pointer, no package rule, no cross-check. In return the mails of a mailing lie in the mailbox from the preparation on, visible there before the approval and taking space; a mailing that is not sent must be discarded to remove them. Until module code has a transaction of its own over several calls, the preparation is visible at `mail` portion by portion. Protecting a prepared mail until it is sent rests on the rights at `mail` and on the hooks of this module. The campaign key is the line, so the tags of a provider name the line, not an id of a row. This supersedes [0008](0008-handed-over-in-the-approvers-identity.md), [0010](0010-cross-check-at-hand-over.md), [0014](0014-rows-are-fixed-once-loaded.md), [0016](0016-the-approval-fingerprints-the-rows.md), [0017](0017-handing-over-moves-by-a-pointer.md) and [0018](0018-a-generator-hands-over.md), and the packages of [0005](0005-a-thin-layer-over-mail.md).
