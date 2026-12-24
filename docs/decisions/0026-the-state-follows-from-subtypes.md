# 0026 — The state of a mailing follows from its subtypes

- Status: accepted
- Date: 2026-12-24

## Context

Up to 0.3.0 the state of a mailing was a set of attributes written by the module: `status`, the pointers `checkedSeq` and `handedSeq`, `generator`, counters and time stamps ([0003](0003-the-module-owns-the-state.md)). Every new step added attributes, the hook on the mailing had to tell state attributes from template attributes under every type key, and work for a drone could only be found by a filter over attributes of the mailing itself. The kernel offers subtypes: a type that requires another and is attached to its object. A subtype can be a processing type, with attempts counted by the kernel, can have rights of its own, a filter of its own and hooks of its own.

## Decision

1. A mailing has no state attribute. Its state follows from the subtypes attached to it: `massmail:Preparing`, `Prepared`, `Discarding`, `Approved`, `HandOver`, `Stopping` and `Closed`. One function reads the state from them in a fixed order; `progress` names it (`draft`, `preparing`, `prepare_failed`, `checked`, `checked_with_errors`, `changed`, `discarding`, `discard_failed`, `handing_over`, `handover_failed`, `sending`, `stopped`, `ending`, `closed`).
2. Each subtype carries only what belongs to its step: the position of the preparation, the numbers and fingerprints of a prepared mailing, what follows a discarding, the approval, the position of the hand-over, whether a stop is final, the numbers of a close.
3. The subtypes are the module's. A hook refuses every create, change and delete of them by anyone but the module's carrier, with the exceptions that are meant as ways to act: a writer of the mailing detaches `Preparing` and attaches `Discarding`; the author and an approver attach and detach `Stopping` and set `final`.
4. Work for the operations drone is a subtype that is a processing type (`Preparing`, `Discarding`, `HandOver`, `Stopping`), each with a filter of its own. The drone's profiles hold rights at these subtypes only.
5. "Changed" is no stored state: `Prepared.input` keeps the fingerprint of the inputs at the preparation, and the state is `changed` when the inputs now give another one.
6. The progress of running work is kept in an object of its own (`massmail:Progress`), outside the state.
7. The state attributes of 0.3.0 stay declared as deprecated, written by the module only. A lifecycle hook brings existing mailings into the new form and empties them at open mailings.

## Alternatives considered

- **Keep the status attribute and add subtypes for the drone's work only:** two sources for the same fact, which can disagree.
- **One subtype with a state field:** the kernel could not count attempts per kind of work, and rights and filters could not be cut per step.
- **Store "changed" when a hook sees a change:** a new version of a letterhead or an asset changes a mailing without any write on it; no hook of the mailing runs.

## Consequences

Attaching and detaching a type is the change of state, visible in the history of the object, and a person can act with a plain order of the kernel where the module allows it. Rights are cut per step: the drone that prepares cannot touch a hand-over. The order in which the subtypes are read is part of the contract and has to stay in one place. A state that depends on two subtypes (approved and handing over) needs both written in one order. Clients of 0.3.0 that read `status` break. This supersedes the state attributes of [0003](0003-the-module-owns-the-state.md) and the records [0015](0015-checking-moves-by-a-pointer.md) and [0025](0025-the-status-rendering-is-no-longer-written.md).
