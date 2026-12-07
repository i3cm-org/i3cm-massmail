# Running the module

## Install

The module is a package of the kernel: the catalog from [`i3cm/`](../../i3cm) and the WebAssembly
component from [`ops/`](../../ops). It requires the modules `base` and `mail`.

| | Version |
|---|---|
| Module `massmail` | `0.1.0`, not released yet; pin a commit |
| Kernel it is built against | 0.12, not tagged yet: CI pins a commit. The profiles name whom they are for (`assign`), which earlier kernels do not know |
| **Planned (next milestone)** | a `mail` module of the 0.12 line that provides `sendRendered` and `cancelCampaign` |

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

The module itself holds no credentials and opens no network connection. It sends nothing yet: the
hand-over to the `mail` module is planned, and with it the sending belongs to `mail` and its
drone.

## The old event reader

`crates/ses-events` still builds `i3cm-ses-events`, but the operation it calls,
`massmail:recordEvent`, and the profile its account needed are gone. Do not run it against this
version of the module; it is kept as the starting point of the drone of the planned module
`mail-ses` ([developer/ses-events.md](../developer/ses-events.md)).

## Limits and sizes

A mailing has at most 2000 rows and a list of at most 16 MiB. A mail is at most `maxMailSizeKb`,
1 to 2048 KiB (default 2048), counted as the `mail` module counts it: the base64 length of HTML,
text, images and attachments. A larger mail fails at its row.

Checking runs in calls of at most 25 rows, which also stop after about two seconds; after a change
the rows are first set back in calls of 50. `loadRecipients` still writes the whole list in one
call. Every call is one order of the kernel and has 10 seconds; a call that runs longer is aborted
with `module.timeout` and has written nothing. A list of many hundred rows is where to expect it
for now: split a list that does not load. The details are in
[architecture](../architecture.md#limits).

**Planned (next milestone):** with the hand-over to the `mail` module, the sending drone and its
access belong to `mail`, `loadRecipients` writes 40 rows per call, and packages are at most 50
mails and 2 MiB. The event reader is replaced by the drone of the new module `mail-ses`, which is
installed and run on its own ([architecture](../architecture.md#next-milestone)).
