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
| See the interface planned for the next milestone | [developer/operations.md](developer/operations.md#planned-interface-next-milestone) |
| Read about the old SES event reader | [developer/ses-events.md](developer/ses-events.md) |
| Try it with sample data | [../examples/club-invitation](../examples/club-invitation/README.md) |

The kernel's own documentation explains objects, rooms, profiles, operations and drones:
[i3cm-base/docs](https://github.com/i3cm-org/i3cm-base/tree/main/docs).

## What is built and what is planned

The pages describe what is built. Three markers separate everything else from it:

- **Built** (no marker): mailings, letterheads and assets; loading the recipient list in portions
  of 40 rows, with rows that only the module writes; checking every mail as an entry for `mail`
  with the kernel's mail merge (`i3cm-text`, feature `merge`), without storing a message;
  previews; approval by a person, bound to what was checked and to the rows; handing the approved
  mails to the `mail` module (`mail:sendRendered`) in packages, in the identity of the person who
  approved, each mail checked again against the approval; cancelling. The own sending queue and
  the SES events are gone. The module is version `0.2.0` (`0.1.0` was the version with its own sending queue), built against
  kernel 0.12, and not released.
- **Planned (next milestone):** specified, not built. A schedule (generator) that hands over in
  the approver's identity; cancelling the mails already queued at `mail`; the state of the mails
  in `progress`. Beside it a
  new module, `mail-ses`, is built for the SES events. See
  [architecture.md#next-milestone](architecture.md#next-milestone) and
  [developer/operations.md](developer/operations.md#planned-interface-next-milestone).
- **Later milestone:** decided in direction only. The letterhead as an object of the base shared
  with single mails; a suppression list (open). See
  [architecture.md#later-milestones](architecture.md#later-milestones).
