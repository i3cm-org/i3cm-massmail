# 0011 — The module freezes nothing

- Status: superseded by [0030](0030-a-closed-mailing-is-frozen.md)
- Date: 2026-12-06

## Context

The kernel can freeze an object so that its content and attributes can no longer change and it cannot be deleted. An approved mailing must not change in what it sends, which suggests freezing the mailing, its template and letterhead, its rows or the approval.

## Decision

1. The module freezes none of its objects: not the mailing with its template, not the rows, not the letterhead and assets, not the approval.
2. That nothing changes after the approval is ensured by the module's hooks ([0003](0003-the-module-owns-the-state.md)) and by the check at hand-over ([0010](0010-cross-check-at-hand-over.md)).
3. The record of what went out is the `mail:Mail`: the `mail` module freezes it when it is sent. It holds the message with its attachments and refers to no object of this module.

## Alternatives considered

- **Freeze the mailing at approval:** a frozen mailing could take neither the pointer of the hand-over nor the stop of `cancel`.
- **Freeze the rows or the approval:** an object with a frozen part, or one a frozen object refers to, cannot be deleted; the mailing with its recipient list would stay for good.

## Consequences

A mailing can be deleted together with its rows once it is no longer needed, which matters for the recipient data in it. The protection of an approved mailing is the module's own code, not a guarantee of the kernel, so the hooks and the cross-check have to be tested as such.
