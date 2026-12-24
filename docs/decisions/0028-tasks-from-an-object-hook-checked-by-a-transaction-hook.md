# 0028 — Tasks are written by an object hook and checked by a transaction hook

- Status: accepted
- Date: 2026-12-24

## Context

A mailing carries a task while a person has to act on it ([0020](0020-tasks-follow-the-state-of-the-mailing.md)). Up to 0.3.0 every operation that changed the state called the function that brings the task in step, after its own write. A change made past the operations, or a new operation that forgot the call, left a task that did not fit. With the state as subtypes ([0026](0026-the-state-follows-from-subtypes.md)) a person may change the state with a plain order of the kernel, where no operation of the module runs at all.

## Decision

1. An object hook in phase `after` (`syncTask`) brings the task of a mailing in step, as the module's carrier, whenever a type is attached to or detached from the mailing, its attributes change, or its mailbox, letterhead or list is linked or unlinked.
2. The task wanted follows from the state alone: `fix_list` (an error of the list), `fix_rows` (rows that could not be built), `prepare_again` (changed after the preparation), `approve` (checked), `closed` (closed); none in any other state. The subject is `<kind> · <detail>` and names nothing of the mailing's content.
3. A transaction hook (`checkTask`) only reads: at the end of every order that changed a mailing it refuses the order when the task of the module does not fit the state, or the task the state wants is missing. "Checked" and "changed" count as one there, because a foreign object can change a mailing without an order on it.
4. Where a write of the module runs no hook of the mailing, the operation brings the task in step itself. What changes without any write on the mailing (a new version of the letterhead) is caught up by the hourly check.
5. A task with another role is someone else's: it is left alone, none of the module's is attached beside it, and the check lets it pass.
6. The task stays a notice: no operation asks whether a task hangs.

## Alternatives considered

- **Keep the call in every operation:** nothing would write the task after a direct attach or detach, and nothing would notice a missing call.
- **Write the task in the transaction hook:** a transaction hook only reads; it cannot write.
- **Only the object hook, no check:** a task detached by hand, or a hook that did not run, would go unnoticed until the hourly check.

## Consequences

The task follows every way the state can change, and an order that would leave it wrong is refused as a whole, so the cause shows at once. A fault in the wanted task or in the hook now refuses orders on mailings instead of leaving a stale task; both functions must agree and are tested together. Orders on a mailing run two more hooks. Frozen mailings are not checked. This supersedes points 1, 5 and 7 of [0020](0020-tasks-follow-the-state-of-the-mailing.md); its other points stand.
