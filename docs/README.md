# Documentation

The `massmail` module sends one template to every row of a recipient list: a mail merge with a
letterhead, one finished mail per row prepared at the module `mail`, previews, and the approval of
a person before any mail gets the order to send.

| You want to | Read |
|---|---|
| Understand how the parts fit together | [architecture.md](architecture.md), then [decisions/](decisions/README.md) for why |
| Set up mailings, letterheads and rights in a tenant | [tenant-admin/README.md](tenant-admin/README.md) |
| Install the module | [operator/README.md](operator/README.md) |
| Go through a mailing call by call, with `curl` | [developer/walkthrough.md](developer/walkthrough.md) |
| Write a template, a letterhead, a recipient list | [developer/templates.md](developer/templates.md) |
| Read the types | [developer/types.md](developer/types.md) |
| Call the operations, see the step contract, hooks, filters, tasks and errors | [developer/operations.md](developer/operations.md) |
| Try it with sample data | [../examples/club-invitation](../examples/club-invitation/README.md) |

The kernel's own documentation explains objects, rooms, profiles, operations and drones:
[i3cm-base/docs](https://github.com/i3cm-org/i3cm-base/tree/main/docs).

## What is built and what comes later

The pages describe what is built, version `0.4.0` of the module. It needs kernel 0.13.0
(pre-releases of 0.13.0 count), a `mail` with `compose` of a finished message, `mail:SendOrder`
and the campaign operations, `tasks`, and the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones). Changes against `0.3.0`:
[CHANGELOG](../CHANGELOG.md) and
[breaking changes](developer/operations.md#breaking-changes-against-030).

What is built:

- mailings, letterheads and assets; the recipient list as an object of its own;
- the state of a mailing as subtypes attached to it, shown by `progress`;
- the preparation in portions by the operations drone: one finished mail per row at `mail`,
  rows that are skipped or cannot be built recorded as `massmail:Row` (no mail), `skip` and
  `unskip` for single rows, an error of the whole list as a
  task for the author;
- previews; discarding prepared mails again;
- the approval by a person, bound to the fingerprint of the prepared mails, with four eyes where
  asked for;
- the hand-over in portions: the order to send on every mail; `mail` sends;
- stopping, resuming and ending through a subtype and the campaign operations of `mail`;
- closing a mailing whose mails are all out, with its numbers, and freezing it once its author
  confirmed the closing task (`confirmClose`);
- a task of the module `tasks` at a mailing while a person has to act on it, written by a hook and
  checked at the end of every order;
- the upgrade of mailings of `0.3.0`.

Known limits of this version: module code has no transaction of its own over several calls yet,
so the preparation and the hand-over run portion by portion (prepared mails are visible at `mail`
before the preparation is complete; a stopped hand-over keeps the portions already handed over);
module code cannot yet report a failure to the kernel itself; numbers are counted by paging
through the mails; the kernel does not check the version of `mail` the module needs. See
[developer/operations.md](developer/operations.md#known-limits-of-this-version).

Events of the provider (SES) are not this module's: a separate module, `mail-ses`, records them,
and `massmail` neither requires nor calls it.

**Later milestone**, decided in direction only: the letterhead as an object of the base shared
with single mails; a suppression list (open). See
[architecture.md#later-milestones](architecture.md#later-milestones).
