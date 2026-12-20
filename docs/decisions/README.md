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
| [0003](0003-the-module-owns-the-state.md) | The module owns the state of a mailing | accepted |
| [0004](0004-the-approval-is-bound-to-what-was-built.md) | The approval is bound to what was built | accepted |
| [0005](0005-a-thin-layer-over-mail.md) | A thin layer over the mail module | accepted |
| [0006](0006-provider-events-in-their-own-module.md) | Provider events in a module of their own | accepted |
| [0007](0007-no-credentials-in-the-module.md) | The module holds no credentials and opens no connection | accepted |
| [0008](0008-handed-over-in-the-approvers-identity.md) | Mails are handed over in the identity of the person who approved | accepted |
| [0009](0009-the-letterhead-is-an-object-of-the-base.md) | The letterhead is an object of the base | proposed (later milestone) |
| [0010](0010-cross-check-at-hand-over.md) | A mail is checked against the approved state when it is handed over | accepted |
| [0011](0011-the-module-freezes-nothing.md) | The module freezes nothing | accepted |
| [0012](0012-no-svg-images.md) | SVG images are refused | accepted |
| [0013](0013-no-suppression-list-yet.md) | No suppression list yet | proposed (open) |
| [0014](0014-rows-are-fixed-once-loaded.md) | Rows are fixed once loaded | accepted (point 4 superseded by [0024](0024-a-list-is-taken-in-not-checked-at-the-door.md)) |
| [0015](0015-checking-moves-by-a-pointer.md) | Checking moves by a pointer | accepted (carried by `stepPrepare` since [0024](0024-a-list-is-taken-in-not-checked-at-the-door.md)) |
| [0016](0016-the-approval-fingerprints-the-rows.md) | The approval fingerprints the rows | accepted |
| [0017](0017-handing-over-moves-by-a-pointer.md) | Handing over moves by a pointer | accepted |
| [0018](0018-a-generator-hands-over.md) | A generator hands over, and removes itself | accepted |
| [0019](0019-stopping-in-two-steps.md) | A mailing is stopped in two steps, also by its dispatcher | accepted |
| [0020](0020-tasks-follow-the-state-of-the-mailing.md) | Tasks follow the state of the mailing | accepted |
| [0021](0021-one-hourly-check-no-schedule-per-mailing.md) | One hourly check, no schedule per mailing | accepted |
| [0022](0022-one-step-operation-for-drone-and-hand.md) | One step operation for the drone and for the hand | accepted |
| [0023](0023-final-list-errors-are-recorded-by-the-module.md) | Final errors of a list are recorded by the module | accepted |
| [0024](0024-a-list-is-taken-in-not-checked-at-the-door.md) | A list is taken in, not checked at the door | accepted |
| [0025](0025-the-status-rendering-is-no-longer-written.md) | The status `rendering` is no longer written | accepted |
