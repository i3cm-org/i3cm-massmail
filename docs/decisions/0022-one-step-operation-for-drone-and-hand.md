# 0022 — One step operation for the drone and for the hand

- Status: accepted; the step now also serves discarding, hand-over and ending; its filters and attributes follow [0026](0026-the-state-follows-from-subtypes.md), points 6 and 7 are superseded by [0031](0031-the-kernel-counts-failed-work.md)
- Date: 2026-12-20

## Context

Reading, loading and checking a list of 2000 rows takes about 130 calls of at most 10 seconds each. With `loadRecipients` and `renderBatch` of 0.2.0 a person, or a script of theirs, makes those calls; nothing goes on when nobody does. The operations drone of i3cm-drones works through objects that a filter of a module names: it is woken by the events of one filter, locks the object from another, and calls an operation of the module until the answer says that nothing is left. Its account should hold no right at the content.

## Decision

1. While a list is prepared, the part `massmail:Preparing` hangs at the mailing. `prepare` and `loadRecipients` attach it; the portion that checks the last row detaches it. Its filters are `needsPrepare` (the drone is woken), `readyToPrepare` (the drone locks; a retry waits until `prepareRetryAfter`) and `preparing` (every one, for the hourly check).
2. One operation, `stepPrepare {id}`, does the next portion. What it does follows from the mailing alone (`rows`, `loaded`, `checkedSeq`, the fingerprint): read the list, load 40 rows, set back 50 rows after a change, or check up to 25 rows. Its answer carries `more: true` exactly while work is left. The same operation serves the drone and a person working by hand.
3. Every portion reads the mailing as the carrier and writes at the version it read. A portion repeated after a lost answer, or one that ran beside another, creates or checks nothing twice; the loser fails with a passing conflict and is repeated.
4. The drone's profile `preparer` holds read and write on `massmail:Preparing` only, so that it sees and locks the mailings being prepared. The hook `checkPreparing` refuses every write of the part but the carrier's; the operations write as the carrier after their checks.
5. `stepPrepare` and `failPrepare` check, in this order: a mailing (`massmail.not_a_mailing`), the part without error state (`massmail.not_preparing`), then the right (write on the part or on the mailing). The drone has no right at a mailing whose part is gone and must hear `not_preparing`, which ends its work on it.
6. A failed portion is reported with `failPrepare`; the module counts the tries and puts the part into its error state with the third, or at once with `status: failed`.
7. Each portion renews `prepareSince`. The hourly check gives the author `prepare_stalled` when it is older than an hour, and passes over a part not in its error state whose `prepareSince` is younger.

## Alternatives considered

- **A job per list:** a single long call does not fit the 10 seconds of an order.
- **Separate operations per phase:** the drone would need to know the phases; a lost answer would leave it guessing which one comes next.
- **A drone with write on the mailing:** it would be able to change what is approved later.

## Consequences

The preparation needs the drone, or a person who calls `stepPrepare` in a loop; without either it stands still and the author gets `prepare_stalled` after an hour. Between two portions the drone gives up its lock, so the author can change the mailing during a preparation; a write that falls into a portion gets `lock.held` and is repeated. Since 0.3.0 `loadRecipients` takes a list in and hands any list of more than 25 rows to the preparation, and `renderBatch` is gone ([0024](0024-a-list-is-taken-in-not-checked-at-the-door.md), [0025](0025-the-status-rendering-is-no-longer-written.md)).
