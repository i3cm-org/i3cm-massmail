# Documentation

The `massmail` module sends one template to every row of a recipient list: a mail merge with a
letterhead, a check of every row, previews and the approval of a person before anything is handed
over for sending.

| You want to | Read |
|---|---|
| Understand how the parts fit together | [architecture.md](architecture.md), then [decisions/](decisions/README.md) for why |
| Set up mailings, letterheads and rights in a tenant | [tenant-admin/README.md](tenant-admin/README.md) |
| Install the module | [operator/README.md](operator/README.md) |
| Go through a mailing call by call, with `curl` | [developer/walkthrough.md](developer/walkthrough.md) |
| Write a template, a letterhead, a recipient list | [developer/templates.md](developer/templates.md) |
| Read the types | [developer/types.md](developer/types.md) |
| Call the operations, see hooks, filters and errors | [developer/operations.md](developer/operations.md) |
| Try it with sample data | [../examples/club-invitation](../examples/club-invitation/README.md) |

The kernel's own documentation explains objects, rooms, profiles, operations and drones:
[i3cm-base/docs](https://github.com/i3cm-org/i3cm-base/tree/main/docs).

## What is built and what comes later

The pages describe what is built, version `0.3.0` of the module, for kernel 0.12.8, `tasks`
0.7.0-alpha.11 and `mail` 0.13.6 or later, with the operations drone of i3cm-drones 0.4.0 or later
for lists of more than 25 rows (changes against `0.2.0`: [CHANGELOG](../CHANGELOG.md)):
mailings, letterheads and assets; taking the recipient list in with one call and preparing it in
portions (read, rows created, mails checked), with rows that only the module writes; checking every mail as an entry for `mail` with the kernel's mail
merge (`i3cm-text`, feature `merge`), without storing a message; previews; approval by a person,
bound to what was checked and to the rows; handing the approved mails to the `mail` module
(`mail:sendRendered`) in packages, in the identity of the person who approved, each mail checked
again against the approval, by a generator that runs once a minute or by hand; stopping in two
steps: the first `cancel` stops only the hand-over, and mails already queued at `mail` keep going
out until further calls (or the generator) cancel them there; the state of the generator and of
the mails in `progress`; a task of the module `tasks` at a mailing while a person has to act on
it (check, fix failed rows, approve, look after a stopped hand-over or rows that failed at it),
attached and detached by the module as the state of the mailing changes.

Events of the provider (SES) are not this module's: a separate module, `mail-ses`, records them,
and `massmail` neither requires nor calls it.

**Later milestone**, decided in direction only: the letterhead as an object of the base shared
with single mails; a suppression list (open). See
[architecture.md#later-milestones](architecture.md#later-milestones).
