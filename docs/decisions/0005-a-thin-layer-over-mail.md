# 0005 — A thin layer over the mail module

- Status: accepted; `mail:sendRendered` and the packages of point 2 are superseded by [0027](0027-prepared-mails-live-at-mail.md), the cancelling of point 3 by [0029](0029-stopping-is-a-subtype.md)
- Date: 2026-12-05

## Context

Version 0.1.0 queued its own deliveries for a sending drone and kept the built messages itself. The `mail` module already stores, sends and files mails with rooms and rights per mailbox. Two sending paths mean two places for retries, cancelling and the record of what went out.

## Decision

1. `massmail` keeps what is particular to a mail merge: the recipient list, building and checking every row, the approval.
2. Every mail of an approved mailing becomes a `mail:Mail` of the mailbox, handed over through `mail:sendRendered` in packages; `mail` takes at most 50 mails and 2 MiB per call, and this module hands over at most 20 rows per package ([0017](0017-handing-over-moves-by-a-pointer.md)). `mail` sends it and keeps it.
3. The mailing is the campaign of these mails: `mail` checks at every package that it is approved. Mails queued but not yet sent are cancelled through `mail:cancelCampaign` ([0019](0019-stopping-in-two-steps.md)).
4. The own queue (`sendJob`, `sent`, the profile `dispatcher`) goes away. Who hands over instead is decided in [0008](0008-handed-over-in-the-approvers-identity.md).

## Alternatives considered

- **Keep an own queue:** duplicates sending, retries and filing.
- **One mail per call:** too slow for thousands of rows within the kernel's time per order.

## Consequences

Mails of a mailing are found with all other mails of the mailbox. Packages must be sized to fit the kernel's time and size limits; a failed package is retried smaller by the caller.
