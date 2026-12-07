# Setting up mailings in a tenant

## Profiles

Give the profiles to groups or accounts as with any module (see the kernel's
[profiles and rights](https://github.com/i3cm-org/i3cm-base/tree/main/docs/tenant-admin)). All
rights apply in the room `massmail` and below.

| Profile | For | May |
|---|---|---|
| `massmail:reader` | anyone who should see mailings | Read mailings, letterheads, assets, deliveries, events and approvals |
| `massmail:author` | people and agents who prepare mailings | Everything of `reader`; create, change and delete mailings, letterheads and assets; load lists, build, preview, cancel. **Not** approve |
| `massmail:approver` | people who release mailings | Everything of `reader`; approve |
| `massmail:dispatcher` | the sending drone only | Read mailings and deliveries; write deliveries while they are queued (see below) |
| `massmail:eventSink` | the event reader only | Read deliveries and events; create events (see below) |
| `massmail:keeper` | nobody | Held by the module's carrier `system` only |

An author also needs read on the mailbox a mailing is sent from (`mail:mailboxUser`); the sending
drone needs the mailbox's SMTP access (`mail:dispatcher`).

**Two profiles write past the module.** Everything else in a mailing is written by the module's
operations only, but these two carry a write right of their own:

- `massmail:dispatcher` may write any attribute and the content of a delivery while it is queued,
  not only report on it: the recipients and the message of a mail that is about to go out.
- `massmail:eventSink` may create events directly, without the checks of `recordEvent`.

Give each to exactly one drone account and to no person, agent or group. Both profiles go away
with the next milestone.

## The approval

Nothing is queued for sending until a person approves the mailing:

- **Only persons approve.** `approve` refuses agents and drones (`massmail.human_required`), even
  when they hold `approver`. Give `approver` to people who check what goes out.
- **The approval is bound to what was built.** It names the number of mails and the fingerprint of
  template, letterhead, assets, list and mailbox. A change after building makes `approve` refuse
  until the mails are built again.
- **Four eyes.** With `fourEyes` on a mailing its author may not approve it; once on, it stays on.
- **Fixed after approval.** An approved or cancelled mailing, its mailbox and its letterhead cannot
  change.
- **Test first.** `redirectTo` sends every mail of a mailing to one address with its subject marked
  `[TEST to …]`; use it with a copy of the mailing before the real one.

## A first mailing

With the sample in [`examples/club-invitation`](../../examples/club-invitation):

1. Create a letterhead from `letterhead/layout.html` and `layout.txt`, and upload `logo.png` and
   `style.css` as its assets (`massmail:Asset`, `role` `asset`, `ownerId` the letterhead, linked to
   it).
2. `createMailing` with `subject`, the body from `message.md`, the letterhead, a mailbox and
   `toColumns: ["to"]`, `ccColumns: ["cc"]`.
3. Upload `recipients.csv` and call `loadRecipients`.
4. `preview` a line, then `renderBatch` until `left` is 0, then `progress`.
5. A person with `approver` calls `approve` with the number of built mails.

[developer/walkthrough.md](../developer/walkthrough.md) has every step as a `curl` call,
[developer/templates.md](../developer/templates.md) explains templates, letterheads and lists.

## Next milestone

**Planned (next milestone)**, not on `main`
([architecture](../architecture.md#next-milestone)):

- Approved mails are handed to the `mail` module and appear there as mails of the mailbox.
- **The person who approves also hands over.** The hand-over runs in the approver's identity, by a
  schedule the approval creates. An approver therefore needs, besides `massmail:approver`, read on
  the mailbox (`mail:mailboxUser`) and the right to create mails in its room (`mail:importer` or
  `mail:clerk`); without it `approve` refuses with `massmail.not_sender`. If that person loses
  these rights or the account is deactivated while a mailing is going out, the hand-over stops;
  what should happen then (another approver takes over, or cancel and start again) is not decided
  yet.
- The profiles `massmail:dispatcher` and `massmail:eventSink` are removed. The sending drone needs
  only its access at `mail`; events are recorded by the new module `mail-ses` with profiles of its
  own.
- The letterhead stays an object of this module. Making it an object shared with single mails is
  work of a **later milestone**.
