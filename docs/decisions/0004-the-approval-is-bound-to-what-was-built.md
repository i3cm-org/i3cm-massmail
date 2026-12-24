# 0004 — The approval is bound to what was built

- Status: accepted; since [0027](0027-prepared-mails-live-at-mail.md) the approval names the fingerprint of the prepared mails, and nothing is built again at the hand-over (point 4)
- Date: 2026-12-04

## Context

A person approves after looking at previews and the number of mails. If the template, the letterhead, an asset or the list changes afterwards, the mails sent would not be the ones approved.

## Decision

1. The mailing keeps a fingerprint of everything its mails are built from: template, letterhead, assets, recipient list, mailbox and its sender address.
2. `approve` names the number of mails and is accepted only when every row is built, none failed and the fingerprint is unchanged; the approval stores the fingerprint.
3. After approval the mailing, its mailbox and its letterhead cannot change.
4. Each row keeps the hash of its built parts (`partsHash`). The mails are built again at hand-over, and the hand-over stops on any difference ([0010](0010-cross-check-at-hand-over.md)); the approval also holds a fingerprint of the rows themselves ([0016](0016-the-approval-fingerprints-the-rows.md)).

## Alternatives considered

- **Approve the template only:** a changed list or letterhead would still go out.

## Consequences

What was approved is what is sent. Changing anything means building again and approving again.
