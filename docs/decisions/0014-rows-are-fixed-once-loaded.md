# 0014 — Rows are fixed once loaded

- Status: accepted; point 4 superseded by [0024](0024-a-list-is-taken-in-not-checked-at-the-door.md)
- Date: 2026-12-07

## Context

A row (`massmail:Delivery`) is a part of its mailing. On kernel 0.12 the rights on a whole always reach its parts, so whoever may write a mailing could also create, change and delete its rows. After the approval such a person could replace a row with one of their own recipients and a hash computed to match, and the check at hand-over ([0010](0010-cross-check-at-hand-over.md)) would compare that row only with itself. The rows also carry the number (`seq`) that decides the order of checking and handing over; a list loaded in several calls must give the same rows and the same numbers in every call.

## Decision

1. Only the module creates, changes or deletes a row. A hook (`checkRow`, phase `before` of `create`, `update` and `delete` of `massmail:Delivery`) refuses everyone but the module's carrier with `massmail.module_only`, in every state of the mailing. Attaching and detaching the type run the same hooks and are refused as well.
2. Rows deleted together with their mailing run no hooks of their own: whoever may delete a mailing deletes it with its rows, without an exception in the hook.
3. The module never changes the values of a row. A row with a mistake in its data cannot be corrected or dropped on its own; a second list is refused (`massmail.already_loaded`). The way out is a new mailing with a corrected list.
4. `loadRecipients` loads the list in portions of at most 40 rows. The first call keeps the reading options of the list and the column settings it depends on (`listOptions`); the following calls read the stored list with those, check it against its SHA-256 and number the rows the same way. While the list is being loaded, the address columns, `skipColumn` and `attachmentColumn` cannot change (`massmail.loading`).
5. Rows are numbered so that rows naming the same per-row file follow each other: rows naming no file first, then by the normalized name of the file, within that by line.

## Alternatives considered

- **Rely on the rights:** on kernel 0.12 the rights of the whole reach the part; the profile of the carrier is not the only way to write a row.
- **Make the row its own object, not a part:** a mailing could then no longer be deleted with its rows, which matters for the recipient data in them.
- **An operation to correct or drop a single row:** possible later; it would have to keep the numbering and the hashes of the approval intact.

## Consequences

The rows an approval was given for are the rows that are handed over, as far as the kernel runs the hook. The check at hand-over against the hashes of the approval stays as a second line. A wrong value in a single row needs a new mailing. Loading takes one call per 40 rows (50 calls for 2000 rows).

Note (0.3.0): `loadRecipients` is called once and the rows are created by the portions of `stepPrepare`, 40 per portion, with the same options and numbering ([0024](0024-a-list-is-taken-in-not-checked-at-the-door.md)). A second list is taken as long as no row is created.
