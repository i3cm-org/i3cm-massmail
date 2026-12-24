# 0023 — Final errors of a list are recorded by the module

- Status: superseded by [0031](0031-the-kernel-counts-failed-work.md)
- Date: 2026-12-20

## Context

Some errors of a list end its preparation: it cannot be read, columns are missing, lines are unusable, no row is left, it has more than 2000 rows, it is larger than 16 MiB, or it is not the content taken in. Repeating the portion does not help. The drone would report such an error with `failPrepare` after it got it as the answer of `stepPrepare`; then the error passes the drone, and its text must be one the drone may hand on. The part of the preparation is read by every holder of `reader`, and the code of its error goes into the subject of a task that whoever may read tasks sees.

## Decision

1. `stepPrepare` writes a final error of the list itself: `prepareStatus: failed` and `prepareError` at the part, the task `prepare_failed` to the author, in the order of the portion. It answers 2xx with `more: false`, so the drone ends its work without a report. No row is created.
2. `prepareError` is `<error_id>: <description>`, at most 2000 characters. It names line numbers and column names only, never a value of the list, also where the check names the address it refuses.
3. Errors of the template, the sender address or the assets are not final errors of the list: the portion fails with them like with a passing error, the drone reports them, and the third try, about three minutes later, puts the part into its error state with them. A person calling `stepPrepare` by hand gets them at once.
4. Passing errors (a failed read, the time of the order, the kernel, a lost race) are answered as errors and write nothing; the drone repeats the portion or reports it with `failPrepare`. An `errorId` given there outside `^[a-z0-9_.]{1,64}$` is kept as `massmail.unknown`, so that the subject of the task stays a code.
5. A content larger than 16 MiB is recognised from `content.size` and not read.

## Alternatives considered

- **Answer final errors as errors and let the drone report them:** the drone would have to know which errors are final, and the error text would pass through it.
- **Keep the error text as it was:** it may hold an address or a cell of the list, which readers of the part and of tasks should not see.

## Consequences

The way out of the error state is a new list with `loadRecipients` while no row is created, a corrected mailing and `prepare`, or a new mailing. `loadRecipients` records the final errors of a small list the same way ([0024](0024-a-list-is-taken-in-not-checked-at-the-door.md)). A list of more than 2000 rows ends in `massmail.too_many_rows`. A person working by hand sees the error in the answer and in `progress` (`prepare.error`), not as an HTTP error.
