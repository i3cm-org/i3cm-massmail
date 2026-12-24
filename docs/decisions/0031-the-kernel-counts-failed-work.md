# 0031 — The kernel counts failed work; the module keeps only errors of the list

- Status: accepted
- Date: 2026-12-24

## Context

Up to 0.3.0 the module counted the failed tries of a preparation itself (`failPrepare`, `prepareTries`, `prepareRetryAfter`, `prepareStatus`) and gave the author a task for every kind of failure, also for one the author could do nothing about ([0022](0022-one-step-operation-for-drone-and-hand.md), [0023](0023-final-list-errors-are-recorded-by-the-module.md)). The kernel now counts the attempts of processing types, sets waiting times, attaches a failure type at the limit and lists such objects for the administrators. With the hand-over, discarding and ending there are four kinds of work, and each would have needed the same counting again.

## Decision

1. The work types `massmail:Preparing`, `Discarding`, `HandOver` and `Stopping` are processing types of the kernel with three attempts. The kernel counts, waits and attaches the failure type; the state of the mailing reads it (`prepare_failed`, `discard_failed`, `handover_failed`).
2. The module counts nothing. `failPrepare` and `failStep`, which the drone calls for a failed portion, have nothing to roll back and answer `{rolledBack: false}`; the drone reports the attempt to the kernel.
3. An error of the list as a whole (it cannot be read, a column is missing, it has no row, it is too large) is no failure of the work. The module keeps it at `Preparing.listError`, without anything of the list's content, the step answers `more: false`, and the author gets the task `fix_list`. The filter the drone finds preparations by leaves such a mailing out.
4. An error of a single row is no failure either: the row gets a placeholder mail with its error ([0027](0027-prepared-mails-live-at-mail.md)), and the mailing is checked with errors.
5. Every other error fails the portion and is passed on. Failed work gives no task: it is the administrators' to look at.
6. A step that can never succeed answers an error with `params.final: true`, for the drone to report as final.
7. Every step answers the same contract: `more`, `tx`, `portion`, `progress`. The module keeps the count of portions written and the count at the start of the drone's run, so that a portion the drone repeats after a lost answer is not done twice.

## Alternatives considered

- **Keep counting in the module:** the same code four times, and two counts of the same failures beside the kernel's.
- **Report every error of a list as failed work:** three attempts and a waiting time for something only the author can mend, and no task for the author.
- **A task for every failure:** the author cannot mend a broken installation or a refusal of `mail`.

## Consequences

One place counts and lists failures, for all modules alike. The author hears only of what the author can mend. Module code cannot yet report a failure to the kernel itself, so a final failure reaches the kernel only through the drone; a step called by hand that fails is not counted at all. The line between an error of the list and failed work is drawn in the module and must stay narrow: only what another list mends. This supersedes [0023](0023-final-list-errors-are-recorded-by-the-module.md) and points 6 and 7 of [0022](0022-one-step-operation-for-drone-and-hand.md).
