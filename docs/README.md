# Documentation

The `massmail` module sends one template to every row of a recipient list: a mail merge with a
letterhead, a check of every row, previews and the approval of a person before anything is queued.

| You want to | Read |
|---|---|
| Understand how the parts fit together | [architecture.md](architecture.md), then [decisions/](decisions/README.md) for why |
| Set up mailings, letterheads and rights in a tenant | [tenant-admin/README.md](tenant-admin/README.md) |
| Install the module and run the event reader | [operator/README.md](operator/README.md) |
| Read the types | [developer/types.md](developer/types.md) |
| Call the operations, see hooks, filters and errors | [developer/operations.md](developer/operations.md) |
| Feed SES events from a queue | [developer/ses-events.md](developer/ses-events.md) |
| Try it with sample data | [../examples/club-invitation](../examples/club-invitation) |

The kernel's own documentation explains objects, rooms, profiles, operations and drones:
[i3cm-base/docs](https://github.com/i3cm-org/i3cm-base/tree/main/docs).

## What is built and what is planned

The pages describe what is on `main`. Where the next milestone changes something, the text says
**planned** and links to [architecture.md#next-milestone](architecture.md#next-milestone). In
short:

- **Built:** mailings, letterheads and assets; loading and checking the recipient list; building
  every mail; previews; approval by a person, bound to what was built; cancelling; the queue for a
  sending drone (`sendJob`, `sent`); recording SES events (`recordEvent`) and the event reader.
- **Planned:** handing the approved mails to the `mail` module (`mail:sendRendered`) in packages
  instead of an own queue; building them with the kernel's `compose` function; the letterhead as
  an object of the `mail` module; the SES events in a module of their own, `mail-ses`.
