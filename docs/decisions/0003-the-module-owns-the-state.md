# 0003 — The module owns the state of a mailing

- Status: accepted; the state is subtypes since [0026](0026-the-state-follows-from-subtypes.md), and the rows are gone with [0027](0027-prepared-mails-live-at-mail.md)
- Date: 2026-12-05

## Context

A mailing passes from draft over checked to approved, and its mails are handed over; it may be cancelled at any time. If authors could write `status`, `renderedHash` or `approvedBy`, the checks of the operations could be skipped by writing the attributes directly.

## Decision

1. The state attributes of a mailing and the rows (deliveries) are written by the module's operations only, as the module's carrier, after their own checks. The approval is created by `approve` in the identity of the person who approves ([0002](0002-only-a-person-approves.md)), so that the right to create it is the right to approve.
2. A hook on the mailing refuses these attributes from everyone else, keeps `fourEyes` on once set, and refuses any change to an approved or cancelled mailing, its mailbox and its letterhead. A hook on the rows refuses every create, change and delete of a row by anyone but the carrier ([0014](0014-rows-are-fixed-once-loaded.md)): on kernel 0.12 the rights on a mailing reach its rows, so the rights alone would not keep them.
3. People and drones get read rights and only the narrow rights the operations ask for. Up to version 0.1.0 two of these were real write rights (the sending drone on queued deliveries, the event drone on events), so their holders could write past the operations; both are gone with [0005](0005-a-thin-layer-over-mail.md) and [0006](0006-provider-events-in-their-own-module.md).

## Alternatives considered

- **Trust the rights alone:** a write right on a mailing would include its state, and its rows.

## Consequences

The rules of the mailing hold whatever tool writes to the kernel. Every change of state goes through an operation, which makes the operations the place to read for what can happen.
