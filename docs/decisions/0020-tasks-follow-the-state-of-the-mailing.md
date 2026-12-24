# 0020 — Tasks follow the state of the mailing

- Status: accepted; points 1, 5 and 7 superseded by [0028](0028-tasks-from-an-object-hook-checked-by-a-transaction-hook.md)
- Date: 2026-12-20

## Context

Some states of a mailing need a person: a loaded or changed draft waits for its check, a checked draft with failed rows for a fix, a checked draft for its approval, a hand-over whose generator rests for the approver, and a mailing whose rows were all handed over may have rows that failed on the way. The platform's module `tasks` lists what people have to do. A module does not keep task objects of its own: it attaches `tasks:Task` to the object that is unfinished, with a responsible role (a profile of the module), and detaches it again. A task with a role is never closed by anyone (`tasks.status_reserved`); it ends only when it is detached. Only the carrier of the module whose type the object carries may write the role.

## Decision

1. Whether a task hangs at a mailing, and which, follows from the mailing's own attributes alone. One function (`sync_task`) compares the task wanted with the task part there and attaches, writes or detaches; every operation that changes that state calls it after its own write.
2. The task is a notice, never a condition: no operation checks whether a task hangs, and the approval stays the act of a person (`approve`).
3. The module writes the task as its carrier `system`: on attaching `subject`, `status: "open"`, `role` and `origin: "massmail"`, every other attribute named empty, and the links of `assignees`; afterwards `subject`, `status: "open"` again if someone closed it, and `assignees`, never `role`. Before a detach it unlinks the ends people may have linked (`assignees`, `escalateTo`, `concerns`, `editor`).
4. `subject` is `<state> · <detail>`: the key of the state and a number or identifier, no sentence and nothing from the mailing (no name, no mail subject, no address). People who may read tasks see it even when they may not read the mailing.
5. Each sync reads the mailing as the carrier immediately before its own write and writes with `expectVersions` on that version, so two syncs at the same time never attach twice: the later one fails with `version.changed`, or with `order.retry` on kernel 0.12.8. Operation and sync run in one order of the kernel; a lost race rolls back the whole call, `mail:sendRendered` included, nothing is written, and the call is repeated.
6. A task part the module did not write (another role, or none) is left alone, and none is attached beside it. A part of the module that `tasks` would refuse (a parent, subtasks, a recurrence) is left as it is. A write the carrier may not make is skipped. None of them aborts the operation.
7. A switch of the build lets the operations leave attaching to the schedule `watch` ([0021](0021-one-hourly-check-no-schedule-per-mailing.md)): they then write no role and mark the mailing with `taskDue` instead, and `watch` attaches as the carrier every 10 minutes. The module is built with attaching in the operation.

## Alternatives considered

- **Tasks as events of the operations** (attach on approve-ready, detach on approve): every path that changes the state would need its own task logic, and a missed path leaves a stale task.
- **Tasks as a condition of `approve`:** a task is a notice for people; making it a gate would let a refused or skipped task write block the mailing.
- **The mailing's name in `subject`:** it would make the line readable in the task list, but the task part is readable to more people than the mailing.

## Consequences

A task appears and disappears with its cause, within the call that caused it: the operations that change the state, the hook `noteChange` after a person's change of a checked draft, and `acknowledge` for rows that failed at the hand-over. A state that no call of the module reaches moves the task only through the hourly check ([0021](0021-one-hourly-check-no-schedule-per-mailing.md)): a resting generator is seen up to an hour later, and a change of an asset or of the letterhead's own values leaves the task `approve` standing until `prepare` asks for a new check, or until the next portion of the preparation. The checks of `tasks` run on every such order; a refusal of `tasks` would abort the operation that caused it, which is why the module writes only what `tasks` accepts and why the switch in point 7 exists. Values under `tasks:Task` at a mailing are not values of the mailing: the hook `checkMailing` passes them, so people can work on the task (status, notes) also at an approved mailing. A mailing outside the module's room gets no task, as the carrier's rights at `tasks:Task` hold in that room only.
