# i3cm-massmail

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
list. The module prepares every mail as a finished message at the `mail` module, shows previews,
and lets a person approve the mailing; no mail gets the order to send before that approval, and
an agent or drone account cannot give it (an agent using a person's credentials counts as that
person).

**State.** The module is a thin layer over the `mail` module. It builds the mails with the
kernel's mail merge (`i3cm-text`, feature `merge`) and has no sending queue of its own.
`acceptList` takes a recipient list in as an object of its own. The operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones) prepares it in portions of 25 rows (a list
of at most 25 rows is prepared within the call): every row becomes one mail in the mailbox of the
mailing, made with `mail:compose`; a row that is skipped or cannot be built becomes no
mail but a row of the mailing (`massmail:Row`), and the author may leave rows out or take them in
again. A person approves the prepared mails with their number. The drone then
gives every mail the order to send (`mail:SendOrder`), portion by portion, and `mail` sends
them. A mailing is stopped and resumed by pausing its campaign at `mail`, and ended by
withdrawing the mails not yet sent. Prepared mails are removed again with `discard`. The state of
a mailing is no attribute: it follows from the subtypes attached to it, and `progress` shows it
with the numbers. While a person has to act on a mailing (mend a list, fix rows, prepare again
after a change, approve, look at a closed mailing), the module attaches a task of the module
`tasks` (`tasks:Task`) to it, with the responsible role `massmail:author` or `massmail:approver`,
and detaches it as soon as the state of the mailing no longer asks for it. A closed mailing is
frozen once its author has confirmed the closing task (`confirmClose`).

Known limits of this version: the preparation and the hand-over run portion by portion, each
portion one order, because module code has no transaction of its own over several calls yet; so
prepared mails are visible at `mail` before the preparation is complete, and a hand-over stopped
in the middle keeps the portions already handed over. Module code cannot yet report a failure to
the kernel itself. Numbers are counted by paging through the mails.

Module version `0.4.0`, for kernel 0.13.0 (pre-releases of 0.13.0 count), `tasks`, a `mail` with
`compose` of a finished message, `mail:SendOrder` and the campaign operations, and the operations
drone. It breaks clients of `0.3.0`: the state attributes, `sendBatch`, `cancel`, `acknowledge`
and the generator are gone; see [CHANGELOG.md](CHANGELOG.md) and
[the breaking changes](docs/developer/operations.md#breaking-changes-against-030). Mailings of
`0.3.0` are brought into the new form by the update. Events of the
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
