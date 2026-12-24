# 0021 — One hourly check, no schedule per mailing

- Status: accepted (point 1); what the check does (points 2 to 6) is superseded by [0028](0028-tasks-from-an-object-hook-checked-by-a-transaction-hook.md) and [0030](0030-a-closed-mailing-is-frozen.md)
- Date: 2026-12-20

## Context

Two states of a mailing change without a call of the module: the kernel lets a generator rest after three failed runs, and a task the operations could not bring in step stays as it was. A module may declare schedules, which the kernel runs as the module's carrier. With kernel 0.12.8 a run of a schedule is one order of 10 seconds: it has no sections with an order of their own, and a write that fails discards everything the run wrote, even when the module code catches the error.

## Decision

1. The module declares one schedule, `watch`, every hour (`FREQ=HOURLY`). There is no schedule per mailing.
2. Its candidates are the mailings of four named filters (`handingOver`, `ownTasks`, `taskDue`, `preparing`), read to the end, ordered by id. It sets `handRestingSince` of an approved mailing whose generator rests, which brings the task `handover_stopped` to the dispatcher, empties it when the generator runs again or is gone, and brings any task in step that is not the wanted one, `prepare_stalled` for a preparation without a portion for an hour included. It detaches the part of the preparation from a cancelled mailing, and passes over a draft whose preparation is not in its error state and whose `prepareSince` is younger than 60 minutes: a drone is working on it, and a write under its lock would discard the run.
3. A run visits the candidates in sections of 10. No section starts after 4 seconds, and no mailing is written after 7 seconds, which leaves a margin to the 10 seconds of the order.
4. A run starts at the candidate (number of the run × 10) modulo the number of candidates, the number being the scheduled time divided by the interval. Nothing is stored between runs: the module has no object per tenant to keep a pointer at, a pointer would be one more write in every run, and a discarded run would lose it and start again at the same mailing. The time moves on also after a discarded run.
5. A run writes each mailing at most once, only where something changes, and without `expectVersions`: a `version.changed` would discard the whole run. A write that attaches a task is the exception (since 0.3.0): it expects the version read, because the kernel answers an attach at the same moment as an operation's with `type.already_attached`, which would count as a failure of the schedule, while `version.changed` passes. A failed write discards the run, and the kernel answers it with the first error of that write whether or not the module catches it; the run passes errors on unchanged, which matters for failed reads and keeps the `error_id` the same. A schedule is a generator of the module: the kernel counts the passing conflicts `lock.held`, `lock.expired`, `version.changed`, `order.retry` and `tenant.busy` as no failure and any other error as one, and after three failures in a row the schedule rests for every mailing. So a run leaves out a mailing it cannot read (but for a passing conflict) or that the carrier may not write.
6. While the operations attach tasks themselves, `watch` only catches up. The build switch of [0020](0020-tasks-follow-the-state-of-the-mailing.md) point 7 moves attaching to `watch`; the rule of the schedule then becomes `FREQ=MINUTELY;INTERVAL=10`, and both are switched together.

## Alternatives considered

- **A schedule per mailing:** the kernel's generators would carry the module's bookkeeping, one more object to create, keep and remove per mailing.
- **A stored pointer:** see point 4.
- **Every minute:** the check would write and read a lot for states that change rarely; and each write competes with a running generator of the same mailing.

## Consequences

The task `handover_stopped` appears up to an hour after the generator came to rest, later when there are more candidates than a run visits; within ⌈candidates / 10⌉ runs every candidate is reached while the list stays the same. A mailing whose write fails lastingly (held under a person's lock) discards every run that reaches it and holds back what the run would set at other mailings; module code cannot read locks to leave such a mailing out. A run that attaches a task at the same moment as an operation fails with `version.changed`: nothing of the run stays, and the kernel runs the occurrence again, as it does after `lock.held`; a task is never attached twice. Its other writes, without a version check, may land on a state that changed meanwhile; the next sync sets it right. A mailing whose write the kernel refuses lastingly for another reason than a passing conflict lets the schedule rest after three runs, until a tenant administrator resumes it. This ends once the kernel gives schedules sections with an order of their own.
