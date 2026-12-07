# The SES event reader

`i3cm-ses-events` ([`crates/ses-events`](../../crates/ses-events)) recorded what Amazon SES
reported after sending at the deliveries of the module. It is a drone: a separate program with its
own account in the tenant.

**It no longer works against this module.** The events have left it: `massmail:recordEvent`,
`massmail:Event` and the profile `massmail:eventSink` are gone. A new module, `mail-ses`, is
planned for the events, with its own type, operation and drone; it records events for the
`mail:Mail` instead of a row. Only the parsing code of this reader is carried over
([architecture](../architecture.md#the-module-mail-ses)). The rest of this page describes the
reader as it was built, for that work.

## How events reach it

SES publishes the events of a configuration set to an SNS topic; an SQS queue subscribes to that
topic. A mailing with `sesConfigurationSet` puts two headers into every mail it builds:

- `X-SES-CONFIGURATION-SET: <configuration set>`
- `X-SES-MESSAGE-TAGS: massmail-mailing=<mailing id>, massmail-delivery=<delivery id>`

SES copies the tags into every event. The reader receives from the queue, finds the delivery by
the tag `massmail-delivery`, calls `massmail:recordEvent` and deletes the queue message only after
the kernel recorded it.

| Queue message | What the reader does |
|---|---|
| An SES event with the tag | Calls `recordEvent`; deletes the message when recorded or recorded before (`duplicate`) |
| The tag names an object that exists but is not a delivery (`massmail.not_a_delivery`) | Deletes the message and logs it |
| The tag names a delivery that was deleted, or one the drone cannot see (`massmail.not_event_sink`) | **Stops with exit code 3, deletes nothing**; see [the known problem](#known-problem-a-deleted-delivery-stops-the-reader) |
| An SES event without the tag (another sender on the same configuration set) | Keeps it (`--foreign keep`, default) or deletes it (`--foreign delete`) |
| A subscription notice of SNS | Deletes it |
| Not JSON, or an SES event type the reader does not know | Keeps it and logs it |
| The kernel is busy, unreachable or answers with any other error (also 400 `massmail.bad_params`) | Keeps it for the next round |
| The kernel refuses the drone's access (401, 403, `massmail.not_event_sink`) | Stops with exit code 3, deletes nothing |

A message the reader keeps returns to the queue after its visibility timeout and is tried again
with every round. Only the queue ends that: give it a redrive policy with a dead-letter queue, or
messages that can never be recorded (unknown types, refused parameters) stay until the queue's
retention period is over. After a round that kept a message the reader waits 5 seconds.

### Known problem: a deleted delivery stops the reader

`recordEvent` asks the kernel whether the caller may create an event at the delivery *before* it
checks that the delivery exists. For a delivery that was deleted the answer is "no", the module
returns `massmail.not_event_sink`, and the reader takes that for a wrong profile: it stops with
exit code 3 and leaves the message in the queue. Started again, it stops at the same message
again.

Until this is fixed:

- Do not delete mailings or deliveries while events for them can still arrive.
- If the reader stops with exit code 3 although its account holds `massmail:eventSink`, look for
  an event of a deleted delivery: remove that message from the queue, or let the queue's redrive
  policy move it to the dead-letter queue after its receive count (each start of the reader counts
  as one receive).

The branch of the reader that deletes the message of a vanished delivery is reached only when the
tag names an object that still exists and is not a delivery. The planned module `mail-ses` checks
the right at its own room instead of at an object named by the event, so an unknown mail is never
a rights error there.

### The event key

One report is recorded once, by its event key:

- With the usual SNS envelope the key is the SNS `MessageId`.
- With **raw message delivery** switched on at the subscription there is no SNS envelope, and the
  key is the SQS `MessageId`.

Both stay the same when the queue delivers a message twice, so a repeat is answered as
`duplicate`. They differ per path, though: the same SES report reaching the queue over two
subscriptions, or once with and once without raw delivery, is recorded twice. Use one subscription
per queue. When a delete fails after recording, the next round records the message again as a
duplicate and deletes it then.

## Running it

```text
i3cm-ses-events --server URL --token-file F --queue-url URL [--region R]
                [--wait SECONDS] [--foreign keep|delete] [--once]
i3cm-ses-events --dry-run FILE
```

| Option | Meaning |
|---|---|
| `--server` | Base URL of the kernel. It must be `https`; `http` is accepted only for `localhost`, `127.0.0.1` and `[::1]` |
| `--token-file` | The file with the drone's token; its account needs the profile `massmail:eventSink`. On Unix the reader refuses a file that group or others can read: `chmod 600` it. An empty or unreadable file is refused as well |
| `--queue-url` | The SQS queue; `--region` if it cannot be read from the URL |
| `--wait` | Long-poll time per receive, 0 to 20 seconds (default 20) |
| `--foreign` | What to do with events without the tag, `keep` (default) or `delete` |
| `--once` | One receive, then stop (for a timer instead of a service) |
| `--dry-run FILE` | Reads queue message bodies from a file (a JSON array of strings, or one per line) and prints the `recordEvent` calls it would make; no network, no keys, no token. [`examples/ses-events.jsonl`](../../examples/ses-events.jsonl) is a sample |

AWS keys come from `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and optionally
`AWS_SESSION_TOKEN`. The key needs `sqs:ReceiveMessage` and `sqs:DeleteMessage` on the queue and
nothing else. The reader never prints a key or the token.

Exit codes: 0 done, 2 wrong use (a missing or wrong option, a server that is not `https`, a token
file that is missing, empty or readable by others), 3 the kernel refused the drone's access.

Try it without a kernel:

```sh
cargo run -p i3cm-ses-events -- --dry-run examples/ses-events.jsonl
```

## What the reader does not check

- The tag `massmail-mailing` is not compared with the delivery's mailing.
- The SNS signature is not verified: restrict who may send to the queue with the queue's access
  policy (only the SNS topic).
