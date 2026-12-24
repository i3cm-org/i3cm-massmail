# 0017 — Handing over moves by a pointer

- Status: superseded by [0027](0027-prepared-mails-live-at-mail.md)
- Date: 2026-12-07

## Context

`sendBatch` hands a package of rows to `mail:sendRendered`, which writes one mail per row and returns it, or the existing mail when the same key was handed over before. The kernel gives one order 10 seconds. Writing every handed row back would double the writes of a package; reading the list to find the next rows would grow with the list ([0015](0015-checking-moves-by-a-pointer.md)).

## Decision

1. The mailing keeps the pointer `handedSeq` and the time `handedAt`, written by the module only: every row up to this `seq` is handed over.
2. `sendBatch` reads the rows from `handedSeq + 1` on by a range on `seq`, hands over at most 20 rows in one call to `mail`, and moves the pointer behind the last row of the package. A package holds at most 2 MiB and the rows of one file only.
3. A handed row stays `rendered`; only a row that `mail` refuses is written, as `failed` with the reason.
4. The key of each mail is the id of its row. If the order fails, it is undone as a whole, the mails `mail` wrote in it included, and the caller repeats the same call; where a mail with the same key exists already, `mail` returns it instead of writing a second one.
5. The order writes the mailing with the version it read, so two calls at the same time cannot move the pointer twice; the second fails and is repeated.

## Alternatives considered

- **Write every handed row back with the id of its mail:** one more write per row; the mail can be found by its key.
- **Pick rows by status:** the kernel orders a query by object id, not by `seq`.

## Consequences

A package writes the mailing and only the refused rows. Whether a row was handed over follows from the pointer; where its mail is, from `mail`. The count of handed rows is `handedSeq` minus the refused rows.
