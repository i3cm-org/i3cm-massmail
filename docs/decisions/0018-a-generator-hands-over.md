# 0018 — A generator hands over, and removes itself

- Status: superseded by [0027](0027-prepared-mails-live-at-mail.md)
- Date: 2026-12-20

## Context

An approved mailing is handed over in packages of at most 20 rows, one call of `sendBatch` each, in the identity of the person who approved ([0008](0008-handed-over-in-the-approvers-identity.md)). A mailing of 2000 rows needs 100 calls. Somebody has to make them without the person sitting at a loop, and the calls must keep running with that person's rights, not with more. The kernel offers generators: an operation of the module run after a recurrence rule, in the identity they were made for, with that identity's rights at each run. The finest rule is once a minute. After three failed runs in a row the kernel lets a generator rest until it is set going again. Each run is one order; a failed call of `mail` aborts it, so a run cannot change its own parameters after a failure.

## Decision

1. `approve` creates the generator unless `autoSend` is `false` (the default is `true`): `FREQ=MINUTELY`, target `massmail:sendBatch {id}`, named `massmail <mailing id>`, in the approver's identity and in the same order as the approval, so a failed approval leaves no generator. Its id is kept in `Mailing.generator`, written by the module only.
2. A run is a plain `sendBatch` with `{id}` (the kernel adds `scheduled`, the time of the run), so with the default `limit` of 20; it follows every check of a call by hand and hands over nothing that was not approved.
3. The generator removes itself: the `sendBatch` that hands over the last row removes it and clears `generator` in the same order; so does a `sendBatch` at a cancelled mailing once `mail` has nothing left to cancel, and any `sendBatch` after the last row that still finds one. A generator already gone counts as removed.
4. A resting generator is set going again by the person, with `sendBatch {id, resume: true}`: after a call that succeeded, handed its own package over and left rows to hand over; the generator runs again at its next full minute. That call is also the place to halve `limit`, or to give up a single row with `giveUp: true` (it becomes `failed`, the pointer moves past it, nothing is handed over).
5. The person may call `sendBatch` by hand at any time beside the generator; two calls at the same time cannot hand a row over twice (the later order fails at the key at `mail` or at the version of the mailing).
6. Only module code can change or remove a generator of the module; neither the person it runs as nor a tenant administrator can remove it. So the module never leaves one behind: a stopped mailing's generator, also a resting one, is removed by the further `cancel` (or the dispatcher's `sendBatch`) that gets `more: false` from `mail`, and a mailing that names a generator cannot be deleted, nor its type detached (`massmail.mailing_fixed`, hook `checkMailing` on delete).
7. `progress` shows the generator's state (`active` or `resting`) and its failures in a row, as the kernel lists the module's generators; a resting generator is otherwise invisible to the person.

## Alternatives considered

- **Only a loop by hand:** fast, but it binds the person to a running client for the length of the mailing, and a mailing stops when the client does.
- **A generator of the module's carrier:** it would run with the carrier's rights instead of the person's, and `mail` would see the carrier, not the person who took responsibility for the mailing.
- **Several packages per run:** the time of each call to `mail` counts into the 10 seconds of the order, and `mail` asks for one `sendRendered` per order.
- **The generator changes its own parameters after a failure:** a failed call aborts the whole run; nothing could be kept from it.

## Consequences

The person approves and does not need to stay. The hand-over runs at 20 rows a minute, 2000 rows in 100 minutes; when every row names its own file, every package is one mail and the generator hands over one mail a minute, so such mailings are handed over faster by a loop by hand. A generator that keeps failing rests after three runs and does nothing until the person acts; `progress` shows it, a `sendBatch` by hand names the cause, and tenant administrators see the notice at the kernel. A mailing with a generator must be stopped completely before it can be deleted. If the person loses a right or the account is deactivated, the generator rests, and no other account continues it. Removing a generator in the run of that generator is the kernel's ordinary `remove` in the run's own order.
