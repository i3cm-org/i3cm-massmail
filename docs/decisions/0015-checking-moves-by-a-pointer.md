# 0015 — Checking moves by a pointer

- Status: accepted; the calls are portions of `stepPrepare` since [0024](0024-a-list-is-taken-in-not-checked-at-the-door.md)
- Date: 2026-12-07

## Context

The kernel gives one order of module code 10 seconds, and `renderBatch` is called many times per mailing (80 calls for 2000 rows). If each call reads every row that is still pending to find the next ones, and orders them itself, the reading grows with the list and can use up the time a call has for checking. The kernel orders a query by object id only.

## Decision

1. The mailing keeps the pointer `checkedSeq`, an attribute written by the module only: every row up to this `seq` is checked, every row after it is `pending`.
2. `renderBatch` reads only the rows from `checkedSeq + 1` to `checkedSeq + limit`, by a range on `seq`, checks them in that order and moves the pointer behind the rows it checked. `left` is `rows − checkedSeq`. A number missing or doubled in the range is `massmail.changed`.
3. After a change of the mailing a call sets up to 50 rows back to `pending`, from the pointer down, and moves the pointer down by as many; `left` is again the rows still to check.
4. `progress` reads only the rows that failed; `pending` and `rendered` follow from `loaded` and the pointer.

## Alternatives considered

- **Read every pending row per call:** simple, but its cost grows with the list in every call.
- **Read by status with a limit:** the kernel orders by object id, not by `seq`, so the next rows in `seq` order cannot be picked that way.

## Consequences

A call reads at most `limit` rows (50 for a reset), whatever the size of the list. The hand-over uses the same kind of range on `seq` with its own pointer (`handedSeq`). The pointer is one more state attribute the hook `checkMailing` keeps from everyone but the module.

Note (0.3.0): `renderBatch` is gone ([0025](0025-the-status-rendering-is-no-longer-written.md)). The pointer, the range and the reset of 50 work as described, in the portions of `stepPrepare` (phase `check`) and within `loadRecipients` and `prepare` for up to 25 rows; what is left is told by `prepare` in `progress`, not by `left`.
