# 0009 — The letterhead is an object of the base

- Status: proposed (direction decided, planned for a later milestone, not specified in detail)
- Date: 2026-12-05

## Context

Mails are built in more than one place: single mails and drafts in the `mail` module, mails of a mailing here. With one function building every mail ([0001](0001-one-function-builds-every-mail.md)), the frame around the body is the remaining difference: `massmail:Letterhead` exists only in this module, so a single mail or a draft cannot use the letterhead of a mailing.

## Decision

1. The letterhead becomes one object that single mails, drafts and mailings read. It belongs to the base, next to the mail object and the function that builds a mail; the ways in and out stay modules.
2. `massmail:Letterhead` and the assets of role `asset` stay as they are until then. The next milestone does not change them.

## Alternatives considered

- **A letterhead type per module:** the same sender would keep the same frame twice, and the two would drift apart.

## Consequences

A mailing and a single mail of the same sender can look the same. The move is a change of type for existing letterheads and their assets; how they are carried over is not specified yet. Until the move, the letterhead of a mailing is protected only by this module's own checks ([0010](0010-cross-check-at-hand-over.md)).
