# Decisions

Decisions that shape the module, in the format of MADR (Markdown Architectural Decision Records).
Each record states its context, the decision, the alternatives considered and the consequences. A
record is not rewritten in substance: a later decision supersedes it and the old record points to
its successor. "Proposed" marks a decision that is not yet confirmed, only decided in direction
or left open; its record says which.

New records start from [the template](0000-template.md).

| Record | Decision | Status |
|---|---|---|
| [0001](0001-one-function-builds-every-mail.md) | One function builds every mail | accepted |
| [0002](0002-only-a-person-approves.md) | Only a person approves a mailing | accepted |
| [0003](0003-the-module-owns-the-state.md) | The module owns the state of a mailing | accepted; the state is subtypes since [0026](0026-the-state-follows-from-subtypes.md), and the rows are gone with [0027](0027-prepared-mails-live-at-mail.md) |
| [0004](0004-the-approval-is-bound-to-what-was-built.md) | The approval is bound to what was built | accepted; since [0027](0027-prepared-mails-live-at-mail.md) the approval names the fingerprint of the prepared mails, and nothing is built again at the hand-over (point 4) |
| [0005](0005-a-thin-layer-over-mail.md) | A thin layer over the mail module | accepted; `mail:sendRendered` and the packages of point 2 are superseded by [0027](0027-prepared-mails-live-at-mail.md), the cancelling of point 3 by [0029](0029-stopping-is-a-subtype.md) |
| [0006](0006-provider-events-in-their-own-module.md) | Provider events in a module of their own | accepted |
| [0007](0007-no-credentials-in-the-module.md) | The module holds no credentials and opens no connection | accepted |
| [0008](0008-handed-over-in-the-approvers-identity.md) | Mails are handed over in the identity of the person who approved | superseded by [0027](0027-prepared-mails-live-at-mail.md) |
| [0009](0009-the-letterhead-is-an-object-of-the-base.md) | The letterhead is an object of the base | proposed (later milestone) |
| [0010](0010-cross-check-at-hand-over.md) | A mail is checked against the approved state when it is handed over | superseded by [0027](0027-prepared-mails-live-at-mail.md) |
| [0011](0011-the-module-freezes-nothing.md) | The module freezes nothing | superseded by [0030](0030-a-closed-mailing-is-frozen.md) |
| [0012](0012-no-svg-images.md) | SVG images are refused | accepted |
| [0013](0013-no-suppression-list-yet.md) | No suppression list yet | proposed (open) |
| [0014](0014-rows-are-fixed-once-loaded.md) | Rows are fixed once loaded | superseded by [0027](0027-prepared-mails-live-at-mail.md) |
| [0015](0015-checking-moves-by-a-pointer.md) | Checking moves by a pointer | superseded by [0026](0026-the-state-follows-from-subtypes.md) and [0027](0027-prepared-mails-live-at-mail.md) |
| [0016](0016-the-approval-fingerprints-the-rows.md) | The approval fingerprints the rows | superseded by [0027](0027-prepared-mails-live-at-mail.md) |
| [0017](0017-handing-over-moves-by-a-pointer.md) | Handing over moves by a pointer | superseded by [0027](0027-prepared-mails-live-at-mail.md) |
| [0018](0018-a-generator-hands-over.md) | A generator hands over, and removes itself | superseded by [0027](0027-prepared-mails-live-at-mail.md) |
| [0019](0019-stopping-in-two-steps.md) | A mailing is stopped in two steps, also by its dispatcher | superseded by [0029](0029-stopping-is-a-subtype.md) |
| [0020](0020-tasks-follow-the-state-of-the-mailing.md) | Tasks follow the state of the mailing | accepted; points 1, 5 and 7 superseded by [0028](0028-tasks-from-an-object-hook-checked-by-a-transaction-hook.md) |
| [0021](0021-one-hourly-check-no-schedule-per-mailing.md) | One hourly check, no schedule per mailing | accepted (point 1); what the check does (points 2 to 6) is superseded by [0028](0028-tasks-from-an-object-hook-checked-by-a-transaction-hook.md) and [0030](0030-a-closed-mailing-is-frozen.md) |
| [0022](0022-one-step-operation-for-drone-and-hand.md) | One step operation for the drone and for the hand | accepted; the step now also serves discarding, hand-over and ending; its filters and attributes follow [0026](0026-the-state-follows-from-subtypes.md), points 6 and 7 are superseded by [0031](0031-the-kernel-counts-failed-work.md) |
| [0023](0023-final-list-errors-are-recorded-by-the-module.md) | Final errors of a list are recorded by the module | superseded by [0031](0031-the-kernel-counts-failed-work.md) |
| [0024](0024-a-list-is-taken-in-not-checked-at-the-door.md) | A list is taken in, not checked at the door | accepted; since [0027](0027-prepared-mails-live-at-mail.md) the list is an object of its own and a list is replaced after discarding (points 2, 3 and 6) |
| [0025](0025-the-status-rendering-is-no-longer-written.md) | The status `rendering` is no longer written | superseded by [0026](0026-the-state-follows-from-subtypes.md) |
| [0026](0026-the-state-follows-from-subtypes.md) | The state of a mailing follows from its subtypes | accepted |
| [0027](0027-prepared-mails-live-at-mail.md) | Prepared mails live at mail and are handed over by an order on each mail | accepted; since [0032](0032-rows-without-a-mail-are-rows-of-the-mailing.md) a row without a mail is a `massmail:Row` (point 3) |
| [0028](0028-tasks-from-an-object-hook-checked-by-a-transaction-hook.md) | Tasks are written by an object hook and checked by a transaction hook | accepted |
| [0029](0029-stopping-is-a-subtype.md) | Stopping is a subtype and the campaign operations of mail | accepted |
| [0030](0030-a-closed-mailing-is-frozen.md) | A closed mailing is frozen | accepted |
| [0031](0031-the-kernel-counts-failed-work.md) | The kernel counts failed work; the module keeps only errors of the list | accepted |
| [0032](0032-rows-without-a-mail-are-rows-of-the-mailing.md) | Rows without a mail are rows of the mailing | accepted |
