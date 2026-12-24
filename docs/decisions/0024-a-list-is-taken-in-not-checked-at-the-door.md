# 0024 — A list is taken in, not checked at the door

- Status: accepted; since [0027](0027-prepared-mails-live-at-mail.md) the list is an object of its own and a list is replaced after discarding (points 2, 3 and 6)
- Date: 2026-12-20

## Context

With 0.2.0, `loadRecipients` read the whole list in every call, checked it and refused it as a whole when one line was wrong; the caller repeated it until every row was created, and checked the mails with `renderBatch`. A list of 16 MiB does not fit into the 10 seconds of an order together with everything else a call does, and a caller who repeats a call that failed by time cannot tell a list error from a passing one. The preparation in portions ([0022](0022-one-step-operation-for-drone-and-hand.md)) reads, loads and checks a list of any size in bounded steps, and records the final errors of a list itself ([0023](0023-final-list-errors-are-recorded-by-the-module.md)).

## Decision

1. `loadRecipients` is called once per list. It refuses only what the caller can mend: no upload (`massmail.bad_params`), no right, no draft, rows created already (`massmail.already_loaded`).
2. It stores the list as the content of the mailing in the caller's identity and keeps the SHA-256 and the size the kernel names for that content (`listSha256`); it reads no more of the list than is bounded whatever the list holds.
3. A list of at most 25 rows and 256 KiB takes a short way: it is read, loaded and checked within the call, in memory, and written only when all of it worked. The rows are created first and checked at the version this gives, so that their ids, which are part of what is handed over, are the real ones.
4. Any other list is marked for the preparation: the part `massmail:Preparing` is attached, and the first portion reads it. A final error of a small list is recorded in the error state at once.
5. An error of the list is no refusal but the error state of the preparation, named by line number and column.
6. A new list replaces the one taken in as long as no row is created.

## Alternatives considered

- **Check the list at the door, as before:** a list large enough to matter does not fit into one call, and a refusal by time looks like a list error.
- **Always leave it to the drone:** a small mailing would need the drone or a loop by hand for two rows.
- **Write the short way in one order:** the ids of the rows are not known before they are created, and a stand-in key would change `partsHash`.

## Consequences

A client calls `loadRecipients` once and follows `progress`; a list of more than 25 rows is not loaded without the operations drone or `stepPrepare` by hand. A faulty list is no longer an HTTP error but `prepare.state: failed` with `prepare.error`. The short way writes twice in one job; if its second check runs out of time, the part is attached and the preparation finishes the check. Supersedes point 4 of [0014](0014-rows-are-fixed-once-loaded.md) (loading in calls of 40 rows) and point 2 of [0015](0015-checking-moves-by-a-pointer.md) as far as it names `renderBatch`.
