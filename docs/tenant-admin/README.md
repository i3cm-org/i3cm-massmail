# Setting up mailings in a tenant

## Profiles

Give the profiles to groups or accounts as with any module (see the kernel's
[profiles and rights](https://github.com/i3cm-org/i3cm-base/tree/main/docs/tenant-admin)). The
profiles act in the room where they are assigned, normally the module's room `massmail`. Keep
mailings in that room or in a room below it: the module's carrier holds its rights there. Which
profiles an account holds the kernel lists with `GET /v1/assignments`.

| Profile | For | May |
|---|---|---|
| `massmail:reader` | persons who should see mailings | Read mailings, their lists, letterheads, assets, approvals, the state of a mailing (its subtypes and their failures), the rows that became no mail (`massmail:Row`), the progress and the tasks of mailings |
| `massmail:author` | persons who prepare mailings | Everything of `reader`; create, change and delete mailings, letterheads, assets and lists; take lists in, preview, ask for a preparation, stop a preparation, leave rows out and take them in again (`skip`, `unskip`), discard; stop, resume and end approved mailings; work on the task of a mailing. **Not** approve. The responsible role of the tasks `fix_list`, `fix_rows`, `prepare_again` and `closed` |
| `massmail:approver` | persons who release mailings | Everything of `reader`; approve; stop, resume and end approved mailings; work on the task of a mailing. The responsible role of the task `approve` |
| `massmail:preparer` | the account of the operations drone that prepares and discards | Read and write `massmail:Preparing` and `massmail:Discarding` and nothing else: it finds and locks the mailings with that work and calls `stepPrepare` and `stepDiscard`. It cannot read a mailing, a list or a mail; the module does the work as its carrier |
| `massmail:handover` | the account of the operations drone that hands over and ends | Read and write `massmail:HandOver` and `massmail:Stopping` and nothing else: it calls `stepHandOver` and `stepCancel` |
| `massmail:keeper` | nobody | Held by the module's carrier `system` only. In the room `massmail` it writes the state of mailings, the lists, the rows without a mail, the progress and the tasks, writes `ownerId` of cloned assets (`massmail:Asset`), and reads the failures of the work (the four failure types). In the room `root` it writes the part `massmail:Recipient` of the mails and their order to send, makes mails through `mail:compose` (with rights at `mail:Mail`, `dms:Document` and `mail:MailAttachment`: a mail is a document of `dms`, and a right on `mail:Mail` does not cover that part), holds the marker `mail:CampaignWrite` (so that `mail` lets it write the unsent mails of its campaigns), and reads mailboxes, campaigns, send logs, accounts of persons and carriers |

Each profile says whom it is for (`assign`): `reader`, `author` and `approver` are given to
persons, `preparer` and `handover` to an account, `keeper` to the carrier.

An author and an approver also need read on the mailbox a mailing is sent from
(`mail:mailboxUser`, assigned as the documentation of `mail` describes). Neither needs a right to
send at `mail`: the module makes the mails and gives them the order to send as its carrier.

The state of a mailing is written by the module only. People act through the operations, or
through the few direct steps the module allows: detaching `massmail:Preparing`, attaching
`massmail:Discarding` (with `then` only), attaching and detaching `massmail:Stopping`
([operations](../developer/operations.md#hooks)).

## The operations drone

The work in portions is done by the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones): preparing a list of more than 25 rows,
discarding prepared mails, handing an approved mailing over, ending a stopped one. Set it up as
its documentation describes, with an account that holds `massmail:preparer` and
`massmail:handover` in the room `massmail` (one account with both, or one each).

**Without the drone** a list of more than 25 rows is not prepared, prepared mails are not
discarded, and **no approved mailing is handed over**: nothing goes out. An account with these
two profiles can do each step by hand ([walkthrough](../developer/walkthrough.md)). `author` and
`approver` do not carry the rights to prepare, discard or hand over step by step.

When work fails, the drone reports it to the kernel. The kernel counts three attempts with a
waiting time between them, then marks the mailing as failed (`prepare_failed`, `discard_failed`,
`handover_failed` in `progress`) and lists it for the administrators, as its documentation of
failures describes. Such a failure gives no task to the author. Look at the cause, mend it, and
resolve the failure at the kernel; for a preparation, `discard` with `then: "prepare"` starts
anew.

## The approval

Nothing gets the order to send until a person approves the mailing:

- **Only persons approve.** `approve` is an operation for persons only: the kernel refuses agents,
  drones and module code (`operation.human_only`), even when they hold `approver`, and the module
  checks it again (`massmail.human_required`). The module knows a person by the account type
  (`base:PersonAccount`): an agent given a person's credentials counts as that person, so keep the
  credentials of approvers to the people themselves. Give `approver` to people who check what goes
  out.
- **The approval is bound to what was prepared.** It names the number of mails and the
  fingerprint of the prepared mails. A change of the template, the mailbox, the letterhead, the
  list or an asset after the preparation makes the mailing `changed`, and `approve` refuses until
  it is prepared anew.
- **No approval with faulty rows.** A mailing with rows that could not be built
  (`checked_with_errors`) is not approved. Correct the list, or mark the rows in the skip column.
- **Four eyes.** A person who holds both `author` and `approver` can approve their own mailings.
  Only `fourEyes: true` on the mailing prevents that: then its author (the account that created
  it) may not approve it; once on, it stays on. Set it when the mailing is created, for example
  `createMailing {"name": "Invitation", "mailbox": "<id>", "subject": "…", "body": "…",
  "toColumns": ["to"], "fourEyes": true}`; `approve` by its author then answers
  `massmail.four_eyes`. Four eyes compares the approver only with the account that created the
  mailing. It does not consider an agent that worked for the approver, nor people who changed the
  mailing later.
- **Without `approver`.** `approve` by a person who may not create a `massmail:Approval` answers
  `rights.denied`, with the hint to ask for `massmail:approver`.
- **What is fixed after approval.** The mails are finished messages at `mail` when the person
  approves: what was prepared is what goes out. The mailing, its mailbox, its letterhead and its
  list cannot change any more, and the list is frozen. A later change of a letterhead or an asset
  does not reach an approved mailing; it only makes other mailings that are prepared and not yet
  approved `changed`.
- **Test first.** With `redirectTo` every mail of a mailing goes to that one address instead, with
  its subject marked `[TEST to …]`; use it with a copy of the mailing before the real one.
- **Who hands over.** The operations drone, with the profile `handover`; the module attaches the
  order to send as its carrier. The person who approved needs no right at `mail` beyond reading
  the mailbox, and the hand-over does not depend on that person's account afterwards.

## Stopping and ending

The author of a mailing and every holder of `approver` may stop an approved mailing.

- **Stop** (`stop {id}`): the campaign of the mailing at `mail` is paused at once; nothing more
  goes out. **Resume** (`resume {id}`) lets it go on.
- **End** (`stop {id, final: true}`): not undone. The operations drone withdraws the mails not
  yet sent, and the mailing is closed with the numbers of what was sent, failed and cancelled.
- A stop holds back only what has not gone out yet.
- Before the approval there is nothing to stop: `discard` removes the prepared mails.

## Closing and deleting

- A mailing whose mails are all out is closed by the module's hourly check, up to an hour after
  the last mail. `progress` then shows `closed` with the numbers.
- A closed mailing gets the task `closed` for its author. The author confirms it with
  `confirmClose {id}`; the task cannot be set done in the views of `tasks`. A person the task is
  assigned to, or whoever may write the mailing, may confirm. The next hourly check then freezes
  the mailing: it stays as the record of what was sent. A mailing nobody confirms stays closed and
  is not frozen.
- An approved mailing is never deleted. A draft is deleted with the kernel's delete; a mailing
  with prepared mails with `discard {id, then: "delete"}`, which removes its mails at `mail` as
  well and needs the right to delete the mailing.
- The mails themselves belong to `mail` and follow its rules. The module asks that they are kept
  out of the archive and get no copy in the sent folder. A prepared mail lies in no folder of the
  mailbox; only sending puts it into the sent folder.

## Preparing a list

`acceptList` takes a list in with one call (`loadRecipients` is another name for it). A list of
at most 25 rows (and 256 KiB) is prepared within that call, as far as 4 seconds allow (the drone
does the rest). Any longer list is prepared by the
operations drone, 25 rows per portion (fewer when the mails are large or slow to build: a
portion starts no further row after 4 seconds); `progress` shows how far it is (`preparing.done` of
`preparing.total`). Every row becomes a mail in the mailbox of the mailing, visible at `mail`
while the preparation still runs; none of them is sent before the approval. A list linked to a
draft directly (a file put into the mailing's folder) is prepared in the same way.

- **An error of the list as a whole** (not readable, a column missing, no row, more than 5000
  rows, larger than 16 MiB) stops the preparation. The author gets the task `fix_list`; `progress`
  names the error in `preparing.listError`, by column name and line number, never with a value of
  the list. Take a corrected list in.
- **A row that cannot become a mail** (a bad address, no To address, a mail that is too large)
  does not stop the list. It becomes no mail but a row with its error (`massmail:Row`, listed by
  `progress`), the mailing is `checked_with_errors`, and the author gets the task `fix_rows`.
  `preview` with the line of a row tells why it fails. Leave the row out (`skip {id, line}`), or
  correct the list, `discard` the prepared mails, and take the list in again.
- **Leaving a row out.** While the mailing is prepared and not approved, the author leaves single
  rows out (`skip`, with a reason) or takes them in again (`unskip`, also a row the skip column
  left out). A row left out becomes no mail; the number to approve and the fingerprint of the
  prepared mails change.
- **Any other failure** (a broken template, a mailbox without a sender address, an asset that
  cannot be read) is failed work: see [the operations drone](#the-operations-drone). `acceptList`
  itself does not fail with it; the list is taken in.
- **After a failed preparation** a new list is taken in at once when no mails were made. When
  mails of the first portions exist, `acceptList` answers `massmail.has_deliveries`: `discard`
  first.

## Tasks

While a person has to act on a mailing, the module attaches a task (`tasks:Task`, of the module
`tasks`) to it and detaches it as soon as the state of the mailing no longer asks for it. It shows
in the views of `tasks`. No profile of `tasks` is needed for that: whoever holds `massmail:reader`
(and so `author` or `approver`) reads the tasks of mailings.

| Task | When | Responsible role | Assigned | What to do |
|---|---|---|---|---|
| `fix_list` | the list has an error as a whole | `massmail:author` | the author | `progress` names the error in `preparing.listError`. Take a corrected list in (`acceptList`), or correct the mailing and call `prepare` |
| `fix_rows` | the mailing is prepared and some rows could not be built | `massmail:author` | the author | correct the list or the template, `discard`, and take the list in again |
| `prepare_again` | a prepared mailing was changed (also: its letterhead or an asset) | `massmail:author` | the author | `discard {id, then: "prepare"}` |
| `approve` | the mailing is prepared without faulty rows | `massmail:approver` | nobody: everyone holding the role sees it | a person holding `massmail:approver` looks at the mails (`preview`) and calls `approve` |
| `closed` | the mailing is closed | `massmail:author` | the author | look at the numbers (`progress`), then call `confirmClose`; the mailing is frozen after that |

The subject of a task is short and names no content of the mailing, for example
`fix_list · massmail.missing_columns`, `fix_rows · 3/2000`, `prepare_again`, `approve · 1997`,
`approve · 1997 · four-eyes` (the author may not approve) or `closed · sent`; open the mailing it
hangs at to see more. Whoever may read tasks sees these lines, also without the right to read the
mailing.

The module keeps the task: an order that leaves a mailing with a task that does not fit its state
is refused (`massmail.task_mismatch`). A change of a letterhead shows in the tasks of the mailings
that use it at the next hourly check, up to an hour later; `progress` shows `changed` at once.

**The hourly check.** The module declares one schedule, `watch`, which the kernel runs every hour:
it closes mailings whose mails are all out, freezes closed ones once their closing task was
confirmed, and brings tasks in step. A run writes at most 200 mailings, oldest first; the rest
waits for the next run. Like every schedule of the kernel it can come to rest after repeated
failures; you see its notice with the kernel's schedules and set it going again there.

## Updating from 0.3.0

The update brings existing mailings into the new form by itself, in sections; while it runs, the
module answers `module.upgrade_pending`.

- **Before the update**, let every approved mailing finish its hand-over, or cancel it, with
  0.3.0. The update refuses while one is still being handed over (`massmail.upgrade_pending`
  names it).
- Finished and cancelled mailings are closed and frozen as records, with their rows.
- Drafts lose their rows and are prepared anew by the operations drone; their list is kept.
- Give the drone's account `massmail:handover` besides `massmail:preparer`. Approvers no longer
  need `mail:importer` or `mail:clerk` for this module.

## A first mailing

With the sample in [`examples/club-invitation`](../../examples/club-invitation):

1. Create a letterhead from `letterhead/layout.html` and `layout.txt`, and upload `logo.png` and
   `style.css` as its assets (`massmail:Asset`, `role` `asset`, `ownerId` the letterhead, linked to
   it).
2. `createMailing` with `subject`, the body from `message.md`, the letterhead, a mailbox and
   `toColumns: ["to"]`, `ccColumns: ["cc"]`. Set `redirectTo` to an address of your own to keep
   the sample from reaching its addresses.
3. Upload `recipients.csv` and call `acceptList`: its two rows are prepared within the call.
4. `preview` a line, then `progress`: `state` is `checked` and the task is `approve`.
5. A person with `approver` calls `approve` with the number of mails. The operations drone gives
   the mails their order to send, and `mail` sends them; `progress` shows `handing_over`, then
   `sending`, and after the hourly check `closed` with the numbers.
6. The author calls `confirmClose`; the next hourly check freezes the mailing.

[developer/walkthrough.md](../developer/walkthrough.md) has every step as a `curl` call,
[developer/templates.md](../developer/templates.md) explains templates, letterheads and lists.

## Other modules and later milestones

- The sending drone needs only its access at `mail` (see the documentation of `mail`). Events of
  the provider (SES) are recorded by the separate module `mail-ses`, with profiles of its own.
- The letterhead stays an object of this module. Making it an object shared with single mails is
  work of a later milestone ([architecture](../architecture.md#later-milestones)).
