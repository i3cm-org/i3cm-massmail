# Running the module

## Install

The module is a package of the kernel: the catalog from [`i3cm/`](../../i3cm) and the WebAssembly
component from [`ops/`](../../ops). It requires the modules `base` and `mail`. Install it into a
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
| A sending drone with the mailbox's SMTP access | sending | Holds the SMTP credentials, takes queued deliveries (`readyToSend`), reports with `sent`. For Amazon SES use its SMTP endpoint |
| The event reader | bounces and complaints | Optional; see [developer/ses-events.md](../developer/ses-events.md) |
| An SES configuration set, SNS topic and SQS queue | the event reader | The configuration set publishes the events to the topic, the queue subscribes; give the queue a dead-letter queue |

The module itself holds no credentials and opens no network connection.

## The event reader as a service

Run `i3cm-ses-events` with its own drone account (profile `massmail:eventSink`, nothing else), a
token file of mode 0600 and the AWS keys of a key that may only receive and delete on the queue.
Either as a long-running service (default) or from a timer with `--once`. Try a configuration
first with `--dry-run` on saved queue messages.

## Limits and sizes

A mailing has at most 2000 rows and a list of at most 16 MiB; a mail is at most `maxMailSizeKb`
(default 5 MiB, at most 40 MiB, the limit of Amazon SES). Building runs in batches of at most 150
mails per call, queueing and cancelling in steps of 500, so no single call runs long.

**Planned:** with the hand-over to the `mail` module, the sending drone and its access belong to
`mail`, packages are at most 50 mails and 2 MB, and the event reader becomes the drone of the
module `mail-ses` ([architecture](../architecture.md#next-milestone)).
