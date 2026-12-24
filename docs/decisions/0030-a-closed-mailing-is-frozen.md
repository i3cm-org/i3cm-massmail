# 0030 — A closed mailing is frozen

- Status: accepted
- Date: 2026-12-24

## Context

Up to 0.3.0 the module froze nothing ([0011](0011-the-module-freezes-nothing.md)): a frozen mailing could take neither the pointer of the hand-over nor a stop, and frozen rows would have kept a mailing with its recipient data from ever being deleted. Both reasons are gone: the state is subtypes ([0026](0026-the-state-follows-from-subtypes.md)), the module keeps no rows ([0027](0027-prepared-mails-live-at-mail.md)), and the work types are declared as not to be frozen. A mailing that has gone out should stay as a record that cannot be changed.

## Decision

1. The recipient list is frozen when the mailing is approved.
2. A mailing whose mails are all out is closed by the hourly check: `massmail:Closed` with reason `sent` and the numbers counted over its mails. A mailing ended by a final stop is closed with reason `ended`.
3. A closed mailing gets a closing task for its author. The author confirms it with `confirmClose`: the module detaches the task and records when and by whom. The hourly check then freezes the mailing.
4. An approved mailing is never deleted, frozen or not. Before the approval a mailing is deleted with its prepared mails by discarding.
5. Mailings of older versions that are finished are closed and frozen by the upgrade, without a closing task.

## Alternatives considered

- **Freeze at the approval:** the hand-over, a stop and the close still have to write the mailing.
- **Freeze at the close without a task:** nobody would be told that a mailing is through, and the numbers would go unseen.
- **Keep freezing nothing:** the record of what was approved and sent would rest on hooks alone.

## Consequences

What was approved and sent stays as it was, guaranteed by the kernel after the freeze and by the hooks before it. A frozen mailing and its frozen list are not deleted; how long recipient data is kept is therefore a matter of the tenant's rules for frozen objects, not of a delete by the author. The freeze waits for a person to confirm the closing. A task with a role cannot be set done at `tasks`, so the confirmation is an operation of this module; until then the mailing is closed, protected by the hooks, and not frozen. This supersedes [0011](0011-the-module-freezes-nothing.md).
