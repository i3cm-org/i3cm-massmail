# Running the module

## Install

The module is a package of the kernel: the catalog from [`i3cm/`](../../i3cm) and the WebAssembly
component from [`ops/`](../../ops). It requires the modules `base` and `mail`.

| | Version |
|---|---|
| Module `massmail` | `0.1.0`, not released yet; pin a commit |
| Kernel it is built against | `v0.11.3` (module interface `i3cm:module@0.7.0`) |
| **Planned (next milestone)** | kernel 0.12 and a `mail` module of the 0.12 line that provides `sendRendered` and `cancelCampaign`. The package on `main` is not meant for kernel 0.12: it declares a right with a condition, which that kernel no longer accepts |

 Install it into a
tenant like any other module (see the kernel's
[operator documentation](https://github.com/i3cm-org/i3cm-base/tree/main/docs/operator)); it creates
the room `massmail`.

Build the component with the Rust target `wasm32-wasip2`:

```sh
cd ops
cargo build --release --target wasm32-wasip2 -p massmail-ops
```

The tests of the logic run on the host without a kernel: `cargo test -p massmail-logic` in `ops/`,
`cargo test` in the root workspace for the event reader.

## What else it needs

| Part | Needed for | Notes |
|---|---|---|
| A `mail:Mailbox` per sender | every mailing | Its `smtpAccount`, else `account`, is the sender address; it must be an address |
| A sending drone with the mailbox's SMTP access | sending | Holds the SMTP credentials, takes queued deliveries (`readyToSend`), reports with `sent`. For Amazon SES use its SMTP endpoint. The module sets no upper limit on `retry` reports: the drone must report `failed` when it gives up |
| The event reader | bounces and complaints | Optional; see [developer/ses-events.md](../developer/ses-events.md) |
| An SES configuration set, SNS topic and SQS queue | the event reader | The configuration set publishes the events to the topic, the queue subscribes; give the queue a dead-letter queue |

The module itself holds no credentials and opens no network connection.

## The event reader as a service

Run `i3cm-ses-events` with its own drone account (profile `massmail:eventSink`, nothing else), a
token file that only its user can read (`chmod 600`; the reader refuses any other) and the AWS
keys of a key that may only receive and delete on the queue. `--server` must be an `https` URL;
`http` is accepted only for `localhost`. Either as a long-running service (default) or from a
timer with `--once`. Try a configuration first with `--dry-run` on saved queue messages.

Exit code 3 means the kernel refused the drone. Besides a wrong token or a missing profile this
also happens for an event of a delivery that was deleted; the reader then stops at the same
message after every restart. See
[the known problem](../developer/ses-events.md#known-problem-a-deleted-delivery-stops-the-reader)
before a service manager restarts it in a loop.

## Limits and sizes

A mailing has at most 2000 rows and a list of at most 16 MiB. A mail is at most `maxMailSizeKb`:
default 5 MiB; the attribute takes up to 40 MiB (the limit of Amazon SES), but a mail above
16 MiB cannot be stored by module code and makes its whole `renderBatch` call fail, so 16 MiB is
the limit in practice.

Building runs in batches of at most 150 mails per call, queueing and cancelling in steps of 500,
and `loadRecipients` writes the whole list in one call. Every call is one order of the kernel and
has 10 seconds; these sizes are not guaranteed to fit. A call that runs longer is aborted with
`module.timeout` and has written nothing. Lists of many hundred rows and mails with large
attachments are where to expect it: build with a smaller `limit`, and split a list that does not
load. The details are in [architecture](../architecture.md#limits).

**Planned (next milestone):** with the hand-over to the `mail` module, the sending drone and its
access belong to `mail`, every call writes at most 50 rows, packages are at most 50 mails and
2 MiB, and a mail is at most 2 MiB. The event reader is replaced by the drone of the new module
`mail-ses`, which is installed and run on its own
([architecture](../architecture.md#next-milestone)).
