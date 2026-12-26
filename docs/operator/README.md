# Running the module

## Install

The module is a package of the kernel: the catalog from [`i3cm/`](../../i3cm) and the WebAssembly
component from [`ops/`](../../ops). It requires the modules `base`, `mail` and `tasks`.

| | Version |
|---|---|
| Module `massmail` | `0.5.0`. Clients, drones and tenants of `0.3.0` break, see [breaking changes](../developer/operations.md#breaking-changes-against-030). Mailings of `0.3.0` are brought into the new form by the update, see [updating](#updating-from-030) |
| Kernel | 0.13.0-beta.1 or later (`minKernel`): the kernel that protects referenced objects and answers the host function `blockers` |
| Module `mail` | A version with `compose` of a finished message (`original: {ticket, sha256}`, `key`), the marker `mail:CampaignWrite`, the order `mail:SendOrder`, the campaign (`mail:Campaign`) with the operations `pauseCampaign`, `resumeCampaign`, `cancelCampaign` and `deleteCampaign` (with `probe`), and the send log (`mail:SendLog`); for kernel 0.13.0-beta.1 the version of `mail` whose `deleteCampaign` unlinks the campaign from the mails left before it deletes the campaign. `requires` names the module, not a version, so the kernel does not check it: check the installed version (`GET /v1/modules`) against the documentation of `mail` |
| Module `tasks` | 0.8.0-alpha.1 or later (tested with 0.8.0-alpha.2): a version for kernel 0.13 that takes a task with a responsible role from another module's carrier (see [tasks](../developer/operations.md#tasks)); cloning a mailing that carries a task needs 0.8.0-alpha.4 or later, with an older one such a clone is refused (see [cloning](../developer/operations.md#cloning)). The kernel does not check the version either |
| Operations drone | The operations drone of [i3cm-drones](https://github.com/i3cm-org/i3cm-drones) in a version that speaks [the step contract](../developer/operations.md#the-step-contract) of this module; see [what else it needs](#what-else-it-needs) |

Install it into a tenant like any other module (see the kernel's
[operator documentation](https://github.com/i3cm-org/i3cm-base/tree/main/docs/operator)); it creates
the room `massmail`.

Build the component with the Rust target `wasm32-wasip2`:

```sh
cd ops
cargo build --release --target wasm32-wasip2 -p massmail-ops
```

The tests of the logic run without a kernel, against a fake kernel: `cargo test -p
massmail-logic` in `ops/`.

## What else it needs

| Part | Needed for | Notes |
|---|---|---|
| A `mail:Mailbox` per sender | every mailing | The first of its `sendFrom`, `smtpAccount` and `account` that is set is the sender address; it must be an address. The prepared mails of a mailing lie in this mailbox |
| The operations drone of [i3cm-drones](https://github.com/i3cm-org/i3cm-drones) | preparing every list of more than 25 rows or 256 KiB, discarding prepared mails, **every hand-over**, ending a stopped mailing | An account with `massmail:preparer` and `massmail:handover` in the room `massmail`; it holds no other right of this module. It finds its work by the filters `massmail:readyToPrepare`, `readyToDiscard`, `readyToHandOver` and `readyToCancel`, locks the mailing, calls `stepPrepare`, `stepDiscard`, `stepHandOver` or `stepCancel` until `more` is false, and reports failed work to the kernel. Its manifest is described in the documentation of i3cm-drones. Without it nothing is handed over unless an account with these profiles calls the steps by hand |
| The sending drone of `mail` | sending | It belongs to `mail`; see its documentation for the rights it needs at the mailbox |

The module declares one schedule (`watch`, hourly); nothing is to be set up for it. It closes
mailings whose mails are all out, so a mailing shows as closed up to an hour after its last mail.
A run lists only mailings that are not frozen, writes at most 200 of them, oldest first, and works
for 6 seconds; the rest waits for the next run. With more than 20000 open mailings of one kind it
fails with `massmail.too_many_open`: close or delete old mailings.

The module itself holds no credentials and opens no network connection. It makes the mails at
`mail` (`mail:compose`) and gives them the order to send (`mail:SendOrder`); queueing, sending and
retrying belong to `mail` and its drone.

## Failed work

The kernel counts failed attempts of the drone's work (three per kind of work, with a waiting
time between them) and then attaches a failure type to the mailing: `massmail:PreparingFailure`,
`DiscardingFailure`, `HandOverFailure` or `StoppingFailure`. Such mailings are listed for the
administrators as the kernel's documentation of failures describes; the module gives no task for
them. `progress` of the mailing shows `prepare_failed`, `discard_failed` or `handover_failed`.

An error of a recipient list as a whole is not failed work: the module keeps it at the mailing and
gives its author a task.

## Updating from 0.3.0

The module declares a lifecycle hook for the update (`upgradeStock`). The kernel runs it once per
tenant, in sections of 10 mailings, and the module's operations answer `module.upgrade_pending`
until it is through.

1. Before the update, every approved mailing must be handed over completely or cancelled with
   `0.3.0`. Otherwise the hook refuses with `massmail.upgrade_pending` and names the mailing;
   nothing is written. Finish or cancel it and update again.
2. Finished and cancelled mailings get `massmail:Closed` and are frozen; their generators are
   removed. Their rows stay as records.
3. Drafts lose their rows (deleted 200 per call), their list becomes a `massmail:RecipientList`,
   and they are marked for a new preparation by the operations drone.
4. Update `mail`, `tasks` and the operations drone to versions that fit (table above), and give
   the drone's account the profile `massmail:handover`.

## Limits and sizes

A mailing has at most 5000 rows and a list of at most 16 MiB. A mail is at most `maxMailSizeKb`,
1 to 2048 KiB (default 2048), counted as the `mail` module counts it: the base64 length of HTML,
text, images and attachments. A larger mail fails at its row.

`acceptList` prepares a list of at most 25 rows and 256 KiB within its call. A longer list is
prepared in portions of 25 rows (fewer once the mails of a portion reach 8 MiB or 4 seconds
have passed since the call began; at least one row), discarded in
portions of 25 mails, and handed over in portions of 50 mails; each portion is one order of the
kernel and is written completely or not at all. A call that runs longer than the kernel allows is
aborted with `module.timeout` and has written nothing. The details are in
[architecture](../architecture.md#limits).

Every prepared mail is a finished message stored at `mail`, from the preparation on: a mailing of
5000 rows with an attachment of 1 MiB holds more than 5 GiB there before anything is sent. Discarding
a mailing removes its mails again.

There are no measured times for this version yet.

Events of the provider (SES) are recorded by the separate module `mail-ses`, installed and run on
its own ([architecture](../architecture.md#events-of-the-provider)).
