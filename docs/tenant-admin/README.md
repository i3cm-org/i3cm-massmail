# Setting up mailings in a tenant

## Profiles

Give the profiles to groups or accounts as with any module (see the kernel's
[profiles and rights](https://github.com/i3cm-org/i3cm-base/tree/main/docs/tenant-admin)). All
rights apply in the room `massmail` and below.

| Profile | For | May |
|---|---|---|
| `massmail:reader` | persons who should see mailings | Read mailings, letterheads, assets, rows and approvals |
| `massmail:author` | persons who prepare mailings | Everything of `reader`; create, change and delete mailings, letterheads and assets; load lists, check, preview, cancel. **Not** approve |
| `massmail:approver` | persons who release mailings | Everything of `reader`; approve; hand over and cancel the mailings they approved |
| `massmail:keeper` | nobody | Held by the module's carrier `system` only |

Each profile says whom it is for (`assign`): `reader`, `author` and `approver` are given to
persons, `keeper` to an account. An author also needs read on the mailbox a mailing is sent from
(`mail:mailboxUser`). The state of a mailing and its rows is written by the module's operations
only. For the rows that takes a hook (`checkRow`): a row is a part of its mailing, and the rights
on the mailing reach it, so `author` alone would let a person change rows. Rows are fixed once
loaded; a mistake in the list needs a new mailing. Deleting a mailing deletes its rows.

## The approval

Nothing is handed over for sending until a person approves the mailing:

- **Only persons approve.** `approve` refuses agents and drones (`massmail.human_required`), even
  when they hold `approver`. The module knows a person by the account type
  (`base:PersonAccount`): an agent given a person's credentials counts as that person, so keep
  the credentials of approvers to the people themselves. Give `approver` to people who check what
  goes out.
- **The approval is bound to what was checked.** It names the number of mails and the fingerprint
  of template, letterhead, assets, list and the sender address of the mailbox. A change after
  checking makes `approve` refuse until the mails are checked again.
- **Four eyes.** With `fourEyes` on a mailing its author may not approve it; once on, it stays on.
  The author is recorded when the mailing is created, and a mailing without a recorded author is
  not approved with four eyes.
- **What is fixed after approval.** An approved or cancelled mailing, and which mailbox and
  letterhead it uses, cannot change. The content of the letterhead, its assets and the mailing's
  assets are not frozen: anyone with `author` can still change them, but then the mailing stops
  handing over (`massmail.changed`) until the old state is put back, or it is cancelled. Nothing
  changed reaches a recipient. A letterhead serves every mailing that uses it: changing it, or one
  of its assets, stops the hand-over of all approved mailings with that letterhead that are not
  handed over completely. Change a letterhead in use only when none of its mailings is running,
  or make a new one.
- **Test first.** With `redirectTo` every mail of a mailing goes to that one address instead, with
  its subject marked `[TEST to …]`; use it with a copy of the mailing before the real one.
- **The person who approves also hands over.** `approve` records the approver as the mailing's
  `dispatcher`, and only that person can hand its mails to `mail` (`sendBatch`), in their own
  identity. By default `approve` creates a generator (a schedule of the kernel) in that person's
  identity, which hands the mails over once a minute, 20 at a time, and removes itself when all
  are handed over; with `autoSend: false` the person calls `sendBatch` alone. An approver
  therefore needs, besides `massmail:approver`, read on the mailbox
  (`mail:mailboxUser`) and the right to create mails in its room (`mail:importer` or
  `mail:clerk`), assigned at the room of the mailbox: `mail` reads that room in the approver's
  identity and refuses the hand-over with `mail.not_a_mailbox` when the approver cannot see it.
  Without the right `approve` refuses with `massmail.not_sender`. If that person loses
  these rights or the account is deactivated while a mailing is going out, the hand-over stops
  and the generator rests; no other account can continue it. Cancel the mailing and create a new
  one.
- **A resting generator.** After three failed runs in a row the kernel lets a generator rest, for
  example when something was changed after the approval. `progress` shows it: `handedSeq` stands
  still and `generatorState` is `resting`. The person who approved then calls `sendBatch` by hand
  (its error names the cause) and sets the generator going again with `resume: true`, or cancels
  the mailing. As tenant administrator you see the notice of a failing generator
  (`GET /v1/generators/notices` of the kernel) and may resume it there; you cannot remove it.
- **Failed rows.** A row `mail` refused at the hand-over is `failed` (filter `handFailed`) and is
  not sent later; its recipients are reached only by a new mailing.
- **Cancelling.** The author (`author`) and the person who approved the mailing may call
  `cancel`. The first call stops the mailing at once: nothing more is handed over, and mails
  already handed to `mail` stay queued there and no longer move into the send window; mails
  already in the send window can still go out. Every further `cancel` cancels up to 50 of those
  mails at `mail`; repeat it while `more` is true. A running generator does this by itself within
  minutes and then removes itself. A further `cancel` needs, at `mail`, `mail:importer` or
  `mail:clerk` at the mailbox, also for the person who approved.
- **Deleting.** A generator of the module can be removed only by the module, not by the person it
  runs as and not by you. So a mailing that names a generator cannot be deleted
  (`massmail.mailing_fixed`). Stop it, and call `cancel` again until `more` is false: that removes
  the generator, also a resting one (`progress` then shows no `generator`). Then delete it. The
  further `cancel` is what removes the generator, and it needs the right to create mails in the
  room of the mailbox (a profile of `mail` that gives `create@mail:Mail`, such as `mail:importer`
  or `mail:clerk`); give that right to the person who stops. Without it the generator stays and
  the mailing cannot be deleted, though nothing more is handed over.

## A first mailing

With the sample in [`examples/club-invitation`](../../examples/club-invitation):

1. Create a letterhead from `letterhead/layout.html` and `layout.txt`, and upload `logo.png` and
   `style.css` as its assets (`massmail:Asset`, `role` `asset`, `ownerId` the letterhead, linked to
   it).
2. `createMailing` with `subject`, the body from `message.md`, the letterhead, a mailbox and
   `toColumns: ["to"]`, `ccColumns: ["cc"]`.
3. Upload `recipients.csv` and call `loadRecipients` until `left` is 0 (40 rows per call).
4. `preview` a line, then `renderBatch` until `left` is 0, then `progress`.
5. A person with `approver` calls `approve` with the number of checked mails. Its generator hands
   a package of mails to `mail` once a minute, which sends them; `progress` with `mails: true`
   shows how far it got. Set `redirectTo` on the mailing first to keep the sample from reaching
   its addresses.

[developer/walkthrough.md](../developer/walkthrough.md) has every step as a `curl` call,
[developer/templates.md](../developer/templates.md) explains templates, letterheads and lists.

## Next milestone

**Planned (next milestone)**, not built yet
([architecture](../architecture.md#next-milestone)):

- The sending drone needs only its access at `mail`; events are recorded by the new module
  `mail-ses` with profiles of its own. (The profiles `massmail:dispatcher` and
  `massmail:eventSink` are removed already.)
- The letterhead stays an object of this module. Making it an object shared with single mails is
  work of a **later milestone**.
