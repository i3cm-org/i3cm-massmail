# 0008 — Mails are handed over in the identity of the person who approved

- Status: accepted (partly built: points 1, 3, 4 and 5 are built; the generator of point 2 is planned; until it is built `approve` refuses `autoSend: true` and takes `false`, so the person calls `sendBatch`)
- Date: 2026-12-06

## Context

When the module becomes a layer over `mail` ([0005](0005-a-thin-layer-over-mail.md)), someone has to call `mail:sendRendered` for every package of an approved mailing. `mail` checks at each call that the mailing is approved, that the caller is the mailing's `dispatcher` and that the caller may create mails in the room of the mailbox. Version 0.1.0 had a profile `dispatcher` for a separate sending account, with a write right under a condition.

## Decision

1. The dispatcher of a mailing is always the person who approved it. `approve` writes that account into `Mailing.dispatcher`; there is no parameter to name another one.
2. `approve` creates a generator (a schedule of the kernel) in the approver's identity that calls `sendBatch` once a minute until every row is handed over. Each run has the rights the person has at that moment. With `autoSend: false` no generator is created and the person calls `sendBatch` directly.
3. The module has no profile for an account that hands over. The profile `dispatcher` is removed.
4. `approve` checks first that the approver may create mails in the room of the mailbox and refuses otherwise (`massmail.not_sender`), so that no mailing is approved that nobody can hand over.
5. `sendBatch` does not replace the approval: it checks the mailing and its approval itself, and `mail` checks status and dispatcher again.

## Alternatives considered

- **A separate account with a profile `dispatcher`:** a second identity that can send what a person approved, with rights of its own to give and to watch; its right needed a condition on the state of an object, which the kernel no longer supports for module profiles.
- **Hand over as the module's carrier:** `mail` reads the mailing and its attachments and checks the right to create mails against the caller. Those checks are meant to be made against the person who took responsibility for the mailing.

## Consequences

One person stands for a mailing from the approval to the last package, and the kernel's history shows it. That person needs rights in `mail` besides `massmail:approver`. If the person loses them or the account is deactivated, the generator rests; the module offers no way for another person to continue it (the kernel lets a tenant admin resume a resting generator, which runs again in the approver's identity); whether a second approver may take over with a new approval is open. The generator runs once a minute, so a large mailing takes its time (with the default package of 20 rows, 2000 rows in 100 minutes); a loop by hand is faster.
