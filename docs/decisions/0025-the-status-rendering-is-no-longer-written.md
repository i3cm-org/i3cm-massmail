# 0025 — The status `rendering` is no longer written

- Status: superseded by [0026](0026-the-state-follows-from-subtypes.md)
- Date: 2026-12-20

## Context

`renderBatch` set a mailing to `rendering` while it had rows left to check and back to `draft` with the last one. The preparation in portions shows its state in the part `massmail:Preparing` and in `prepare` of `progress`; it never wrote `rendering`. With `renderBatch` gone, nothing has a reason to write it, but drafts of 0.2.0 may still carry it, and the status is declared in the type.

## Decision

1. `renderBatch` is gone: it answers `massmail.unknown_operation` with a hint that names `prepare` and `stepPrepare`.
2. No operation writes `rendering`. It stays declared, and counts as a draft everywhere; every write of the module at such a mailing sets `draft`.
3. What the check has left is told by `prepare` (`state`, `phase`) and by `checkedSeq`, `rows` and `loaded` in `progress`.

## Alternatives considered

- **Remove `rendering` from the type:** drafts of 0.2.0 that carry it would no longer fit their type.
- **Write `rendering` during the preparation:** a second place for the same state, and one more write per portion.

## Consequences

Clients that waited for `rendering` to end wait for `prepare.state` `none` instead. The status can be removed from the type once no draft of 0.2.0 is left.
