# 0010 — A mail is checked against the approved state when it is handed over

- Status: superseded by [0027](0027-prepared-mails-live-at-mail.md)
- Date: 2026-12-05

## Context

With the hand-over to `mail` ([0005](0005-a-thin-layer-over-mail.md)) the module no longer stores a finished message per row before the approval: `mail` writes the message, and the module hands over the parts (subject, recipients, text, HTML, images, attachments, headers). The parts are built when a package is handed over, which is after the approval. The letterhead and the assets are not locked after the approval, so without a check what goes out could differ from what was approved ([0004](0004-the-approval-is-bound-to-what-was-built.md)).

## Decision

1. `renderBatch` (since 0.3.0: the check of the preparation) builds the parts of every row for checking and keeps a hash of them at the row (`partsHash`): subject, To, Cc, Bcc, text, HTML, the images, the attachments and the headers, exactly as they would go to `mail`.
2. `sendBatch` builds the parts again and compares the hash. On a difference, or when a row can no longer be built, the whole call fails (`massmail.changed`, `massmail.render_failed`) and nothing is handed over.
3. The sender address of the mailbox at the time of the approval is kept at the mailing and compared before every package, and the fingerprint of the mailing (template, letterhead, assets, list, mailbox and sender address) is computed again and compared with the approval's.
4. Attachments go to `mail` by id and `mail` reads them during the call. Their media type is part of `partsHash`, and after the call every attachment must still be at the version it was hashed at; otherwise the call fails and the mails queued in it are discarded with the order.
5. This rests on the mail merge being a pure function: no input from outside, no clock, no randomness. The same input gives the same parts.

## Alternatives considered

- **Store the built parts of every row before the approval and hand over the stored ones:** one stored content per row in every building call, which is what makes the building calls of the current implementation too slow for the kernel's time per order.
- **Lock the letterhead and the assets after the approval:** a letterhead is shared by mailings, and frozen parts would make a mailing impossible to delete ([0011](0011-the-module-freezes-nothing.md)).

## Consequences

A change after the approval stops the mailing instead of reaching recipients, also a change of an asset the mails do not use; whoever puts the old state back can continue, otherwise the mailing is cancelled. Every mail is built twice, and every package reads all assets again, which is why they are limited to 8 MiB together. The check of the attachments' versions relies on the kernel showing within one order what another order committed meanwhile (the database at the isolation level READ COMMITTED); an expected hash per attachment in the call would make `mail` itself refuse a different file. Files attached per row enter the mailing's fingerprint by size and version only; their bytes are covered by the hash of the row at hand-over.
