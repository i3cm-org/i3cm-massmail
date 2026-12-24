# 0032 — Rows without a mail are rows of the mailing

- Status: accepted
- Date: 2026-12-24

## Context

Since [0027](0027-prepared-mails-live-at-mail.md) every line of a list had exactly one mail at `mail`: a row left out by the skip column, and a row whose mail could not be built, got a placeholder mail without recipients and without a message, marked at `massmail:Recipient`. `mail` now stores a mail of a mailing only as a finished message (`mail:compose` with `original`), checks its sender and recipients against the mailbox and the parameters, and stores no mail without one. A placeholder has no message to give.

## Decision

1. A row that is left out or cannot be built becomes no mail. The module records it as `massmail:Row` in the room of the mailing, part of the mailing (frozen and deleted with it): `mailingId`, `line`, `values`, and `skipped` (the reason) or `error`.
2. `massmail:Recipient` is carried by built mails only: `line`, `values`, `partsHash`, `warnings`.
3. Every line of a prepared list is recorded exactly once, as a mail or as a row. The transaction hook `checkDeliveries` checks both together: no line twice, and mails plus rows equal `Prepared.total` while the mailing is not approved.
4. While a mailing is checked and not approved, the author leaves a row out (`skip`: its mail is deleted, a row takes its place) or takes one in again (`unskip`: its mail is built and stored, the row deleted). Both write `Prepared` and its fingerprint anew, so an approval seen before no longer fits.
5. Every preparation names the module's carrier as the mailing's `dispatcher`, the account `mail` stores the mails of the campaign for.

## Alternatives considered

- **Keep placeholder mails:** `mail` stores no mail without a message, and a mail that is never sent has no place in a mailbox.
- **Keep the rows only as numbers:** the author could not see which row failed, nor take a single row in again.
- **Rows for every line:** a second record beside every mail, written and counted twice.

## Consequences

The numbers of a mailing come from two sources, its mails at `mail` and its rows in the module; the close counts both. The rows of a mailing are read with the profile `reader`; `progress` lists the first of them. This supersedes point 3 of [0027](0027-prepared-mails-live-at-mail.md) and point 4 of [0031](0031-the-kernel-counts-failed-work.md) as far as the placeholder mail is concerned.
