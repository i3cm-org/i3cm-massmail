# Setting up mailings in a tenant

## Profiles

Give the profiles to groups or accounts as with any module (see the kernel's
[profiles and rights](https://github.com/i3cm-org/i3cm-base/tree/main/docs/tenant-admin)). The
profiles act in the room where they are assigned, normally the module's room `massmail`. For
mailings in a room of their own (`room` of `createMailing`), assign them there as well. Which
profiles an account holds the kernel lists with `GET /v1/assignments` (see its profiles and rights
documentation).

| Profile | For | May |
|---|---|---|
| `massmail:reader` | persons who should see mailings | Read mailings, letterheads, assets, rows, approvals, the preparation of a list and the tasks of mailings |
| `massmail:author` | persons who prepare mailings | Everything of `reader`; create, change and delete mailings, letterheads and assets; load lists, check, preview, cancel; work on the task of a mailing. **Not** approve. The responsible role of the tasks of checking a mailing |
| `massmail:approver` | persons who release mailings | Everything of `reader`; approve; hand over and cancel the mailings they approved; work on the task of a mailing. The responsible role of the tasks of approving and handing over |
| `massmail:preparer` | the account of the operations drone | Read and write the preparation of a list (`massmail:Preparing`) and nothing else: it sees the mailings being prepared and locks them while it works on one; it cannot read or write a mailing or its rows. The module refuses its writes of the part itself (`checkPreparing`) and does the work as its carrier |
| `massmail:keeper` | nobody | Held by the module's carrier `system` only. Besides the mailings, rows and tasks in the room `massmail` it reads, in the room `root`: `mail:Mailbox` (the kernel shows the reference of a mailing to its mailbox only to a reader of the mailbox, so the module tells a mailbox the caller may not read from a missing one), `base:PersonAccount` (to tell a person from an agent or a drone before an approval) and `base:Carrier` (the end `assignees` of a task refers to it, and the kernel links only an account the linker can read) |

Each profile says whom it is for (`assign`): `reader`, `author` and `approver` are given to persons,
`preparer` and `keeper` to an account. An author also needs read on the mailbox a mailing is sent
from (`mail:mailboxUser`, assigned as the documentation of `mail` describes). The state of a mailing
and its rows is written by the module's operations only. For the rows that takes a hook
(`checkRow`): a row is a part of its mailing, and the rights on the mailing reach it, so `author`
alone would let a person change rows. Rows cannot be changed once they are loaded; a mistake in
the list needs a new mailing. Deleting a mailing deletes its rows.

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
- **Four eyes.** A person who holds both `author` and `approver` can approve their own mailings.
  Only `fourEyes: true` on the mailing prevents that: then its author may not approve it; once
  on, it stays on. The author is recorded when the mailing is created, and a mailing without a
  recorded author is not approved with four eyes. Set it when the mailing is created, for
  example `createMailing {"name": "Invitation", "mailbox": "<id>", "subject": "…", "body": "…",
  "toColumns": ["to"], "fourEyes": true}`; `approve` by its author then answers
  `massmail.four_eyes`.
- **Without `approver`.** `approve` by a person who may not create a `massmail:Approval` answers
  the kernel's `rights.denied` (status 404), with the hint to ask for `massmail:approver`.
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
  (`mail:mailboxUser`) and the right to create mails at it (`mail:importer` or `mail:clerk`;
  from `mail` 0.13.6 on assigned without a room, or at the room of the mailbox). Without the
  right `approve` refuses with `massmail.not_sender`. If that person loses
  these rights or the account is deactivated while a mailing is going out, the hand-over stops
  and the generator rests; no other account can continue it. Cancel the mailing and create a new
  one.
- **A resting generator.** After three failed runs in a row the kernel lets a generator rest, for
  example when something was changed after the approval. `progress` shows it: `handedSeq` stands
  still and `generatorState` is `resting`. Within an hour the module's hourly check notices it and
  gives the person who approved the task `handover_stopped`. That person then calls `sendBatch` by
  hand (its error names the cause) and sets the generator going again with `resume: true`, or
  cancels the mailing. As tenant administrator you see the notice of a failing generator
  (`GET /v1/generators/notices` of the kernel) and may resume it there; you cannot remove it.
- **The hourly check.** The module declares one schedule, `watch`, which the kernel runs every hour
  as a generator of the module: it notices resting generators (`handover_stopped`) and preparations
  nobody works on (`prepare_stalled`), and brings tasks in step that no call did. Like every
  generator it rests after three failed runs in a row; then no `handover_stopped` and no
  `prepare_stalled` appears any more. Runs that fail on a lock or another passing conflict do not
  count; the kernel runs them again. It sees the generators of approved mailings, which run in the
  approvers' identities, with their state. You see its notice under `GET
  /v1/generators/notices` and set it going again with `POST /v1/generators/{id}/resume`.
- **Failed rows.** A row `mail` refused at the hand-over is `failed` (filter `handFailed`) and is
  not sent later; its recipients are reached only by a new mailing. Once every row is handed over,
  the person who approved (or an author) accepts the failed rows with `acknowledge {id}`, which
  ends the task `rows_not_handed`.
- **Cancelling.** The author (`author`) and the person who approved the mailing may call `cancel`.
  The first call stops the hand-over at once: nothing more is handed over. **It does not hold back
  the mails already handed to `mail`:** they keep going out at the send rate of the mailbox until a
  further `cancel` cancels them there, up to 50 per call; so call `cancel` again at once and repeat
  it while `more` is true. A running generator does this by itself at its next run, within a minute,
  and then removes itself; without a generator (`autoSend: false`) only the further calls by hand
  stop them. A further `cancel` needs, at `mail`, `mail:importer` or `mail:clerk`, also for the
  person who approved; and with `mail` before 0.15 only the person who approved can make it (an
  author gets `mail.not_campaign_dispatcher`), with `mail` 0.15 and later anyone who may send from
  the mailbox and read the mailing. A stop holds back only what has not gone out yet: when the
  mailbox sends without throttling, a whole package (up to 20 mails) may be sent before the stop
  reaches it. Where more must be held back, approve with `autoSend: false` and hand over by hand
  with a small `limit`.
- **Deleting.** A generator of the module can be removed only by the module, not by the person it
  runs as and not by you. So a mailing that names a generator cannot be deleted
  (`massmail.mailing_fixed`). Stop it, and call `cancel` again until `more` is false: that removes
  the generator, also a resting one (`progress` then shows no `generator`). Then delete it. The
  further `cancel` is what removes the generator, made with the right to create mails at the mailbox
  (`mail:importer` or `mail:clerk`); with `mail` before 0.15 only by the person who approved (or by
  the generator, running in that person's identity, once you resume it). If, with `mail` 0.13, that
  person is not there and the generator rests, the generator stays and the mailing cannot be
  deleted, though nothing more is handed over.

## Preparing a list

`loadRecipients` takes a list in with one call. A list of at most 25 rows (and 256 KiB) is loaded
and checked within that call. Any longer list is marked for preparation (the part
`massmail:Preparing`), and the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones) (0.4.0 or later) reads, loads and checks it
portion by portion with `stepPrepare` until the mark is gone. Set the drone up as its
documentation describes, with an account that holds `massmail:preparer` in the room `massmail`.
**Without the drone, a list of more than 25 rows is not loaded** unless an author calls
`stepPrepare {id}` in a loop while `more` is `true`. `progress` shows the preparation as `prepare`
(`working`, `waiting` after a failed try, `failed`). While it runs, `approve` refuses with
`massmail.loading`; an author may still change the mailing between two portions (a change made
while the drone holds the mailing gets `lock.held`; repeat it). After a change of a checked
mailing, `prepare {id}` asks for a new check.

When the list cannot be used (not readable, columns missing, unusable lines, no row, more than
2000 rows, larger than 16 MiB, replaced), the preparation stops in its error state and the author
gets the task `prepare_failed`; the error names line numbers and columns, no values. Call
`loadRecipients` with a corrected list (as long as no row was created), or correct the mailing and
call `prepare {id}` again, or create a new mailing. Errors of the template, the sender address or
the assets stop it as well, after three tries of the drone, about three minutes.

## Tasks

While a person has to act on a mailing, the module attaches a task (`tasks:Task`, of the module
`tasks`) to it and detaches it as soon as the state of the mailing no longer asks for it; nobody
closes it by hand. It shows in the views of `tasks` (`open`, `roles`; `mine` for the accounts
assigned). No profile of `tasks` is needed for that: whoever holds `massmail:reader` (and so
`author` or `approver`) reads the tasks of mailings.

| Task | When | Responsible role | Assigned | What to do |
|---|---|---|---|---|
| `prepare_failed` | the [preparation](#preparing-a-list) of a draft's list stopped in its error state | `massmail:author` | the author (`createdBy`) | `progress` names the error in `prepare.error`. A code of the list (`massmail.bad_list`, `bad_rows`, `missing_columns`, `too_many_rows`, `list_too_large`, `no_rows`, `changed`) asks for a corrected list: `loadRecipients` again while no row is created, otherwise a new mailing. Any other code names its own cause (the template, the sender, an asset, the time): mend it and call `prepare` |
| `prepare_stalled` | the preparation had no portion for an hour (no drone works on it), as the hourly check finds it | `massmail:author` | the author | check that the drone runs and that its account holds `massmail:preparer` in the room `massmail`, or call `stepPrepare` by hand while `more` is `true` |
| `check_needed` | a loaded and checked draft was changed after its check | `massmail:author` | the author (`createdBy`) | call `prepare`; the drone, or `stepPrepare` by hand, finishes a check of more than 25 rows |
| `rows_failed` | every mail of a draft is checked and some failed | `massmail:author` | the author | find the rows with the filter `renderFailed`; the reason is in `renderError`. Fix the template, the letterhead or the file and check again (`prepare`, then the preparation until `prepare.state` is `none`). If the fault is in the list itself, the rows cannot be changed: create a new mailing, and stop this one: call `cancel` until `more` is false |
| `approve` | every mail of a draft is checked and none failed | `massmail:approver` | nobody: everyone holding the role sees it | a person holding `massmail:approver` looks at the mails (`preview`) and calls `approve` |
| `handover_stopped` | the generator of an approved mailing rests, as the hourly check of the module (`watch`) finds it, up to an hour later | `massmail:approver` | the person who approved (`dispatcher`) | see "A resting generator" above: `sendBatch` by hand, then `resume: true`, or stop the mailing |
| `rows_not_handed` | every row is handed over, some failed, and nobody acknowledged them | `massmail:approver` | the person who approved | look at the rows with the filter `handFailed`, then call `acknowledge {id}` |

After a change of an asset, of the letterhead's own values or of the mailbox's sender address,
the task `approve` stays, and `approve` refuses with `massmail.changed` until `prepare` has the
mails checked again or the next portion of the preparation does.

The subject of a task is short and names no content of the mailing, for example
`prepare_failed · massmail.bad_rows`, `check_needed`,
`rows_failed · 3/2000`, `approve · 2000` or `approve · 2000 · four-eyes` (the author may not
approve) or `rows_not_handed · 3/2000`; open the mailing it hangs at to see more. The task
`rows_not_handed` ends when the person who approved, or an author, calls `acknowledge`. Whoever
may read tasks sees these lines, also without the
right to read the mailing. A mailing outside the room `massmail` (or a room below it) gets no task,
because the module's rights at tasks hold there only. Holders of `author` and `approver` may work
on a task (status `in_progress` or `waiting`, notes); `done` and `cancelled` are refused by
`tasks`, as for every task with a role.

## A first mailing

With the sample in [`examples/club-invitation`](../../examples/club-invitation):

1. Create a letterhead from `letterhead/layout.html` and `layout.txt`, and upload `logo.png` and
   `style.css` as its assets (`massmail:Asset`, `role` `asset`, `ownerId` the letterhead, linked to
   it).
2. `createMailing` with `subject`, the body from `message.md`, the letterhead, a mailbox and
   `toColumns: ["to"]`, `ccColumns: ["cc"]`.
3. Upload `recipients.csv` and call `loadRecipients` once: its two rows are loaded and checked
   within the call.
4. `preview` a line, then `progress`: `prepare.state` is `none` and the task is `approve`.
5. A person with `approver` calls `approve` with the number of checked mails. Its generator hands
   a package of mails to `mail` once a minute, which sends them; `progress` with `mails: true`
   shows how far it got. Set `redirectTo` on the mailing first to keep the sample from reaching
   its addresses.

[developer/walkthrough.md](../developer/walkthrough.md) has every step as a `curl` call,
[developer/templates.md](../developer/templates.md) explains templates, letterheads and lists.

## Other modules and later milestones

- The sending drone needs only its access at `mail` (see the documentation of `mail`). Events of
  the provider (SES) are recorded by the separate module `mail-ses`, with profiles of its own.
  The profiles `massmail:dispatcher` and `massmail:eventSink` of version 0.1.0 are gone.
- The letterhead stays an object of this module. Making it an object shared with single mails is
  work of a later milestone ([architecture](../architecture.md#later-milestones)).
