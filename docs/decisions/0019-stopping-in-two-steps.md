# 0019 — A mailing is stopped in two steps, also by its dispatcher

- Status: superseded by [0029](0029-stopping-is-a-subtype.md)
- Date: 2026-12-20

## Context

A mailing must be stoppable at any moment, also while its mails are being handed over. Mails already handed over are queued at `mail`; `mail:cancelCampaign` cancels them, at most 50 per call, and the caller repeats while `more` is true. A failed call of another module aborts the whole order of the kernel, even when the module code catches the error: a stop that calls `mail` in the same order would be taken back whenever `mail` refuses, for example because the caller lacks a right there. `mail` itself only cancels queued mails through `mail:cancelCampaign`: with the versions of `mail` this release was tested with (0.13.6), its send window reads the status of the mailing as the carrier of `mail`, which may not read `massmail:Mailing`, so mails already queued keep going out until they are cancelled.

The person who approved hands the mailing over and is its `dispatcher`; a generator runs in that person's name ([0018](0018-a-generator-hands-over.md)). With the profile `massmail:approver` that person only reads mailings, while `cancel` needs write on the mailing. Without more, the person who hands a mailing over could not stop it.

## Decision

1. The first `cancel` writes only `status = cancelled` at the mailing, as the module's carrier at the version read, and does not call `mail`. It always succeeds (or is repeated on `version.changed`, or `order.retry` on kernel 0.12.8), and acts at once on the hand-over: `sendBatch` hands nothing over, and `mail` takes no further mail of the mailing. It does not hold back the mails already queued at `mail`; they keep going out until the second step cancels them, so the caller calls `cancel` again at once.
2. Every further `cancel` calls `mail:cancelCampaign {mailbox, campaign}` once, in the caller's identity, and passes `cancelled` and `more` on; the caller repeats while `more` is true. When `more` is false it removes the mailing's generator, also a resting one, which nobody but the module could remove. A mailing that was never approved has nothing at `mail`, and the call answers without calling it.
3. A `sendBatch` at a cancelled mailing does the same, so a running generator finishes the second step by itself and removes itself when `more` is false.
4. `cancel` may be called by anyone who may write the mailing and by the account in `Mailing.dispatcher`. This second right is one condition in the code and can be withdrawn without touching anything else.

## Alternatives considered

- **Cancel at `mail` in the first call:** a refusal of `mail` would undo the stop.
- **Only write the status, and leave the queued mails to the caller at `mail`:** the caller needs to know `mail`'s operation and its parameters, and a running generator would keep failing at a cancelled mailing.
- **Give the dispatcher write on the mailing:** write would let the person change a draft as well, which `approver` deliberately does not include.
- **Leave stopping to authors only:** the person whose name the generator runs under could not stop it.

## Consequences

A stop is two kinds of call with two answers: the first names `handedSeq` and, in `more`, whether a further call has anything to do (rows were handed over, or a generator is to be removed), the further ones name the mails cancelled at `mail`. Between the two steps, queued mails keep going out at the send rate of the mailbox: the generator does the second step at its next run, within a minute; without a generator only a call by hand does it. A further `cancel` needs, at `mail`, the right to create mails at the mailbox, for everyone, the dispatcher included (`mail.not_sender` otherwise), and then to be the dispatcher or the mailing to be cancelled: with `mail` 0.15 and later anyone who may send from the mailbox and read the mailing; with `mail` before 0.15, which reads that status only as its own carrier, only the dispatcher (or the generator running as the dispatcher), and anyone else gets `mail.not_campaign_dispatcher`. When, with `mail` before 0.15, the generator rests and the dispatcher does not act, the mails stay queued and go out, and the mailing cannot be deleted. Without the right the error of `mail` comes back, and the stop of the first call stands. The person who approved can always stop what they hand over, without being able to change it.
