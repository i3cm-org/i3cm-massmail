# Running the module

## Install

The module is a package of the kernel: the catalog from [`i3cm/`](../../i3cm) and the WebAssembly
component from [`ops/`](../../ops). It requires the modules `base`, `mail` and `tasks`.

| | Version |
|---|---|
| Module `massmail` | `0.3.0` (clients of `0.2.0` break, see [breaking changes](../developer/operations.md#breaking-changes-against-020); drafts of `0.2.0` are taken over as they are; `0.1.0` was the version with its own sending queue; there is no migration of its data, see [breaking changes](../developer/operations.md#breaking-changes-against-010)) |
| Kernel | 0.12.8 or later (`minKernel`) |
| Module `tasks` | 0.7.0-alpha.11 or later: the module attaches `tasks:Task` with a responsible role to a mailing (see [tasks](../developer/operations.md#tasks)). A kernel may bring an older `tasks` with it: check the installed version (`GET /v1/modules`) and install 0.7.0-alpha.11 or later yourself. `requires` names the module, not a version, so the kernel does not check it |
| Module `mail` | 0.13.6 or later: `sendRendered`, `cancelCampaign`, the mailbox attribute `sendFrom`, and the right to create mails at a mailbox without an assignment at its room. With 0.15 and later not only the dispatcher can cancel the queued mails of a stopped mailing ([stopping](../developer/operations.md#stopping-in-two-steps)) |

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
| A `mail:Mailbox` per sender | every mailing | The first of its `sendFrom`, `smtpAccount` and `account` that is set is the sender address; it must be an address |
| The operations drone `massmail-prepare` of [i3cm-drones](https://github.com/i3cm-org/i3cm-drones) (0.4.0 or later) | every list of more than 25 rows or 256 KiB ([`loadRecipients`](../developer/operations.md#taking-a-list-in) takes it in, the drone [prepares it in portions](../developer/operations.md#preparing-a-list-in-portions)) | An account with `massmail:preparer` in the room `massmail`; it holds no other right. It is woken by `massmail:needsPrepare`, locks from `massmail:readyToPrepare` and calls `stepPrepare` and `failPrepare`; its manifest is described in the documentation of i3cm-drones. Without it, such a list is not loaded unless an author calls `stepPrepare` by hand; the hourly check gives the author `prepare_stalled` after an hour |

The module declares one schedule (`watch`, hourly); nothing is to be set up for it. Like every
schedule it rests after three failed runs in a row, until a tenant administrator resumes it
([the hourly check](../tenant-admin/README.md#the-approval)).

The module itself holds no credentials and opens no network connection. It hands the approved
mails to the `mail` module (`mail:sendRendered`); queueing, sending and retrying belong to `mail`
and its drone.

## Limits and sizes

A mailing has at most 2000 rows and a list of at most 16 MiB. A mail is at most `maxMailSizeKb`,
1 to 2048 KiB (default 2048), counted as the `mail` module counts it: the base64 length of HTML,
text, images and attachments. A larger mail fails at its row.

`loadRecipients` loads and checks a list of at most 25 rows and 256 KiB within its call; a longer
list is prepared in portions, each one order: the first reads the list, then 40 rows are created
per portion, then checked in portions of at most 25 rows, which also stop after about two seconds
and read only the rows they check; after a change the rows are first set back in portions of 50. Every call is one order of the kernel and has 10
seconds; a call that runs longer is aborted with `module.timeout` and has written nothing. `approve`
is the one call that reads every row of a mailing. A hand-over (`sendBatch`) is one package of at
most 20 mails and 2 MiB, reads at most 40 rows and writes only the rows `mail` refused. The details
are in [architecture](../architecture.md#limits).

Measured on a test installation with kernel 0.12.6 and mail 0.13.6, SMTP catcher (with 0.2.0, the
same work as a portion): creating 40 rows takes about 0.6 s, checking 25 rows about 0.4 s, `approve` of
2000 rows 0.8 s, `sendBatch` (20 rows) about 3 s. The generator hands over 20 rows a minute, 2000
rows in about 100 minutes; a loop by hand with one file per recipient about 80 rows a minute
([measured values](../architecture.md#measured)).

The sending drone and its access belong to `mail`; see its documentation for the rights the drone
needs at the mailbox. Events of the provider (SES) are recorded by the separate module
`mail-ses`, installed and run on its own ([architecture](../architecture.md#events-of-the-provider)).
