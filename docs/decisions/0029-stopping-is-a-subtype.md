# 0029 — Stopping is a subtype and the campaign operations of mail

- Status: accepted
- Date: 2026-12-24

## Context

Up to 0.3.0 a mailing was stopped in two steps ([0019](0019-stopping-in-two-steps.md)): the first `cancel` wrote the status, further calls cancelled the queued mails at `mail`, 50 per call, in the caller's identity. Between the two steps queued mails kept going out; who could make the further calls depended on the version of `mail` and on who had approved. A stop could not be taken back. The module `mail` now knows a campaign and offers `pauseCampaign`, `resumeCampaign`, `cancelCampaign` and `deleteCampaign`.

## Decision

1. Stopping is the subtype `massmail:Stopping` at an approved mailing that is not closed. `stop` attaches it; the author and an approver may attach it directly.
2. A hook in phase `after` pauses the campaign at `mail` as the module's carrier when the subtype is attached, in the same order. Nothing more goes out.
3. Detaching the subtype, by `resume` or directly, resumes the campaign through the same hook.
4. With `final` the mailing ends, and an ending is not undone. `Stopping` with `final` is work for the operations drone: `stepCancel` cancels the campaign at `mail` one section per call until `mail` answers that nothing is left, then counts the mails and closes the mailing (`massmail:Closed`, reason `ended`).
5. A hand-over that is still running hands nothing further over once the mailing is ending. A stop without `final` does not hold the hand-over back: mails that get their order wait at `mail` while the campaign is paused.
6. Before the approval nothing is stopped: prepared mails are discarded ([0027](0027-prepared-mails-live-at-mail.md)).

## Alternatives considered

- **Keep `cancel` in two steps:** the gap in which queued mails keep going out, and the dependence on the caller's rights at `mail`.
- **Call `mail` from the operation only:** a stop by a plain attach would not reach `mail`.
- **Cancel instead of pause:** a stop could not be taken back, and a short halt to look at something would end the mailing.

## Consequences

A stop acts at once and can be taken back; ending is a separate, final decision. Who may stop is a right at one subtype, held by `author` and `approver`, and independent of who approved. Pausing and cancelling are `mail`'s operations: when `mail` refuses in the hook, the order that attaches the subtype fails as a whole and the stop does not stand, so the caller sees the error and repeats. What happens to a mail that is being sent at the moment of a stop is decided at `mail`. This supersedes [0019](0019-stopping-in-two-steps.md).
