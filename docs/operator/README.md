# Running the module

## Install

The module is a package of the kernel: the catalog from [`i3cm/`](../../i3cm) and the WebAssembly
component from [`ops/`](../../ops). It requires the modules `base` and `mail`.

| | Version |
|---|---|
| Module `massmail` | `0.2.0`, not released yet; pin a commit (`0.1.0` was the version with its own sending queue) |
| Kernel it is built against | 0.12, not tagged yet: CI pins a commit. The profiles name whom they are for (`assign`), which earlier kernels do not know |
| Module `mail` | of the 0.12 line, providing `sendRendered`, `cancelCampaign` and the mailbox attribute `sendFrom` |

Install it into a tenant like any other module (see the kernel's
[operator documentation](https://github.com/i3cm-org/i3cm-base/tree/main/docs/operator)); it creates
the room `massmail`.

Build the component with the Rust target `wasm32-wasip2`:

```sh
cd ops
cargo build --release --target wasm32-wasip2 -p massmail-ops
```

The tests of the logic run on the host without a kernel, against a fake kernel:
`cargo test -p massmail-logic` in `ops/`, `cargo test` in the root workspace for the old event
reader.

## What else it needs

| Part | Needed for | Notes |
|---|---|---|
| A `mail:Mailbox` per sender | every mailing | The first of its `sendFrom`, `smtpAccount` and `account` that is set is the sender address; it must be an address |

The module itself holds no credentials and opens no network connection. It hands the approved
mails to the `mail` module (`mail:sendRendered`); queueing, sending and retrying belong to `mail`
and its drone.

## The old event reader

`crates/ses-events` still builds `i3cm-ses-events`, but the operation it calls,
`massmail:recordEvent`, and the profile its account needed are gone. Do not run it against this
version of the module; it is kept as the starting point of the drone of the planned module
`mail-ses` ([developer/ses-events.md](../developer/ses-events.md)).

## Limits and sizes

A mailing has at most 2000 rows and a list of at most 16 MiB. A mail is at most `maxMailSizeKb`,
1 to 2048 KiB (default 2048), counted as the `mail` module counts it: the base64 length of HTML,
text, images and attachments. A larger mail fails at its row.

`loadRecipients` writes 40 rows per call; checking runs in calls of at most 25 rows, which also
stop after about two seconds and read only the rows they check; after a change the rows are first
set back in calls of 50. Every call is one order of the kernel and has 10 seconds; a call that
runs longer is aborted with `module.timeout` and has written nothing. `approve` is the one call
that reads every row of a mailing. A hand-over (`sendBatch`) is one package of at most 20 mails
and 2 MiB, reads at most 40 rows and writes only the rows `mail` refused. The details are in
[architecture](../architecture.md#limits).

The sending drone and its access belong to `mail`. **Planned (next milestone):** the event reader is replaced by the drone of the new module `mail-ses`, which is
installed and run on its own ([architecture](../architecture.md#next-milestone)).
