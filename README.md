# i3cm-massmail

Due to limitations in my Claude plan, work on the next milestone is paused: this repo contains the current implementation plus the spec and decisions for the next milestone; its implementation will be delivered soon.

**i3cm brings agentic work to systems of record.** AI agents are fast, flexible and productive. Business software has to be traceable, true to its data and reliable. i3cm joins the two. Every change is a transaction and creates a new version, nothing is overwritten, and every state can be traced and restored. That makes it safe to let agents work directly on the data a business depends on. The same base scales from one person's knowledge store to replacing an ERP.

**Agents work the way they already do.** Today's agents are at home with Unix tools and file systems: `ls`, `cat`, `grep`, `find`, editors and pipes. i3cm meets them there instead of inventing a protocol of their own. The data appears as a file system, and Unix tools read and write it, with the same rights and the same versioning as the API. Agents need no adapter and no training on a new interface, so they work at full speed; our current tests confirm this.

**From notes to an application — if you want one.** Agents like to work in plain Markdown files: notes, decisions, task lists. In i3cm such a working folder is data from the first line — every file is an object with a type and a history — and it can stay that way: flexible, changed by agents and people as the work requires. When a way of working has proven itself, it can be turned into an application with rights, checks and a user interface, while the files remain the same objects. An existing wiki is brought in with one tool, and a mere pile of documents is first turned into such a wiki the way agents already do well.

**Quickstart.** One command starts i3cm on your machine: `podman run --rm -it -v $XDG_RUNTIME_DIR/podman/podman.sock:/run/podman.sock ghcr.io/i3cm-org/i3cm-start:<version> up single`. Details, Docker, macOS and Windows, and the start prompts for agents are in [i3cm-start](https://github.com/i3cm-org/i3cm-start) ([start prompts](https://github.com/i3cm-org/i3cm-start/tree/main/prompts)).

**Under heavy development.** i3cm is young and moves fast. Interfaces, data formats and module contracts are not stable yet, and by design they will change until 1.0. Pin exact versions and expect breaking changes.

**Built with agentic software engineering.** Agents write most of the code, tests and documentation. People set the direction, make the decisions and are responsible for the result. Agents built on other models than the one that wrote a change review it, and every design decision is recorded.

**Free as a base, open for business.** We believe that base software like this should be free: it opens up many possibilities and leaves users in control of their own systems. That is why i3cm is open source under Apache-2.0. We invite everyone to contribute general-purpose modules as open source too, and we also want specialised software on top of i3cm to be offered under commercial licenses. Apache-2.0 allows both, and its explicit patent grant protects everyone who uses or contributes to i3cm.

**Contributions welcome.** Ideas, questions, bug reports and code are all welcome. Topics where help is especially wanted are collected in the [Discussions](https://github.com/i3cm-org/i3cm-base/discussions). The [documentation](https://github.com/i3cm-org/i3cm-base/tree/main/docs) explains the concepts.

**This repository** is the `massmail` module of [i3cm](https://github.com/i3cm-org/i3cm-base). Modules bring the business functions, such as tasks, documents and mail. The kernel provides objects, versions, rights and the interfaces for people and agents.

It is a mail merge, namespace `massmail:`: a mailing combines a template, a letterhead and a list of recipients into one mail per row of the
list. The module checks the list, checks every mail as the `mail` module will take it, shows
previews, and lets a person approve the mailing; nothing is handed over for sending before that
approval, and an agent or drone account cannot give it (an agent using a person's credentials
counts as that person).

**State.** The module is a thin layer over the `mail` module. The mails are checked with the
kernel's mail merge (`i3cm-text`, feature `merge`); the module stores no message and has no
sending queue of its own. `loadRecipients` takes a list in with one call: a list of at most 25
rows is loaded and checked within that call; a longer one is prepared in portions (read, rows
created, mails checked) by the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones) (0.4.0 or later, required for lists of more
than 25 rows) or by a person calling `stepPrepare`; `progress` shows how far it got. Its rows can
be written by the module only. The approval creates a generator that hands the mails to `mail:sendRendered`
once a minute in packages, in the identity of the person who approved, each mail checked again
against the approval; that person may also hand over by hand. A mailing is stopped in two steps:
the first `cancel` stops the hand-over at once; mails already queued at `mail` keep going out
until further calls (or the generator) cancel them there. `progress` shows the rows, the generator and the mails at `mail` by state.
While a person has to act on a mailing (mend a list whose preparation failed or stalled, check a
draft changed after its check, fix rows that failed,
approve a checked draft, look after a hand-over that stopped or rows that failed at it), the module
attaches a task of the module `tasks` (`tasks:Task`) to it, with the responsible role
`massmail:author` or `massmail:approver`, and detaches it as soon as the state of the mailing no
longer asks for it; nobody closes it by hand.
Module version `0.3.0`, for kernel 0.12.8, `tasks` 0.7.0-alpha.11 and `mail` 0.13.6 or later.
It breaks clients of `0.2.0`: `loadRecipients` is called once and `renderBatch` is gone; see
[CHANGELOG.md](CHANGELOG.md) and
[the breaking changes](docs/developer/operations.md#breaking-changes-against-020). Events of the
provider (SES) are recorded by a separate module, `mail-ses`, which this module neither requires
nor calls. Making the letterhead an object shared with single mails is a later milestone
([docs/architecture.md](docs/architecture.md#later-milestones)).

| You want to | Read |
|---|---|
| Understand how it works | [docs/architecture.md](docs/architecture.md), [docs/decisions/](docs/decisions/README.md) |
| Set up mailings and rights in a tenant | [docs/tenant-admin/README.md](docs/tenant-admin/README.md) |
| Run the module | [docs/operator/README.md](docs/operator/README.md) |
| Call the operations, read the types | [docs/developer/types.md](docs/developer/types.md), [docs/developer/operations.md](docs/developer/operations.md) |
| Write a template, a letterhead, a list | [docs/developer/templates.md](docs/developer/templates.md) |
| Try it, call by call with `curl` | [docs/developer/walkthrough.md](docs/developer/walkthrough.md) with [examples/club-invitation](examples/club-invitation/README.md) |

## License

Apache-2.0, see [LICENSE](LICENSE).
