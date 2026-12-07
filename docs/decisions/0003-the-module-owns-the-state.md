# 0003 — The module owns the state of a mailing

- Status: accepted
- Date: 2026-12-05

## Context

A mailing passes from draft over built to approved and sent. If authors could write `status`, `renderedHash` or `approvedBy`, the checks of the operations could be skipped by writing the attributes directly.

## Decision

1. The state attributes of a mailing, the deliveries, the approvals and the events are written by the module's operations only, as the module's carrier, after their own checks.
2. A hook on the mailing refuses these attributes from everyone else, keeps `fourEyes` on once set, and refuses any change to an approved or cancelled mailing, its mailbox and its letterhead.
3. People and drones get read rights and only the narrow rights the operations ask for. In the current implementation (on `main`) two of these are real write rights (the sending drone on queued deliveries, the event drone on events), so their holders can write past the operations; both go away with [0005](0005-a-thin-layer-over-mail.md) and [0006](0006-provider-events-in-their-own-module.md).

## Alternatives considered

- **Trust the rights alone:** a write right on a mailing would include its state.

## Consequences

The rules of the mailing hold whatever tool writes to the kernel. Every change of state goes through an operation, which makes the operations the place to read for what can happen.
