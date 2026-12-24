# 0016 — The approval fingerprints the rows

- Status: superseded by [0027](0027-prepared-mails-live-at-mail.md)
- Date: 2026-12-07

## Context

The approval is bound to the mailing's fingerprint ([0004](0004-the-approval-is-bound-to-what-was-built.md)), and each row keeps the hash of its built parts (`partsHash`). The check at hand-over ([0010](0010-cross-check-at-hand-over.md)) compares the parts built again with that hash. A row whose recipient was changed together with a matching `partsHash`, or a row deleted and created again under the same `seq`, would pass that comparison, because it is compared only with itself. Rows are kept from everyone but the module ([0014](0014-rows-are-fixed-once-loaded.md)), but the approval should not depend on that alone. The approval itself is an object; a forged or second approval must not count.

## Decision

1. `approve` reads every row once, in `seq` order, and requires the rows `1` to `rows`, each once and all `rendered`.
2. The approval holds `rowHashes`: per block of 20 rows by `seq`, the SHA-256 of the list of `[seq, id, partsHash]` of its rows. The id of a row is part of the hash, so a row created again has a different hash even with the same content.
3. `sendBatch` reads the blocks its package comes from (at most 40 rows), computes their hashes again and compares them with the approval before it builds anything; any difference is `massmail.changed` and nothing is handed over.
4. The hook `checkApproval` lets only the module change or delete an approval, and at the end of the order that creates one it checks the approval against the mailing: status `approved`, the same approver and time, the same fingerprint, and no second approval of the mailing.

## Alternatives considered

- **One hash over all rows:** the hand-over would have to read the whole list for every package.
- **Compare every row with the approval one by one:** the approval would have to hold one entry per row and grow with the list.
- **Trust the hook on rows alone:** a single rule would carry the whole protection.

## Consequences

A package costs at most two blocks of reading besides its own rows. The approval grows by one hash per 20 rows (100 hashes for 2000 rows). A row that changed after the approval stops the mailing at the package that contains it; rows already handed over are not affected.
