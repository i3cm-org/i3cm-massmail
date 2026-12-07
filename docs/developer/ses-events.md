# The SES event reader

`i3cm-ses-events` ([`crates/ses-events`](../../crates/ses-events)) records what Amazon SES reports
after sending at the deliveries of the module. It is a drone: a separate program with its own
account in the tenant. **Planned:** it moves into the module `mail-ses` and records events at the
`mail:Mail` instead of a delivery ([architecture](../architecture.md#next-milestone)).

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
| The delivery no longer exists | Deletes the message and logs it |
| An SES event without the tag (another sender on the same configuration set) | Keeps it (`--foreign keep`, default) or deletes it (`--foreign delete`) |
| A subscription notice of SNS | Deletes it |
| Not readable | Keeps it; the queue's redrive policy moves it to a dead-letter queue after its receive count |
| The kernel is busy or unreachable | Keeps it for the next round |
| The kernel refuses the drone's access | Stops with exit code 3, deletes nothing |

The event key is the SNS message id, so the same report is recorded once even when the queue
delivers it twice. When a delete fails after recording, the next round records the message again as
a duplicate and deletes it then.

## Running it

```text
i3cm-ses-events --server URL --token-file F --queue-url URL [--region R]
                [--wait SECONDS] [--foreign keep|delete] [--once]
i3cm-ses-events --dry-run FILE
```

| Option | Meaning |
|---|---|
| `--server` | Base URL of the kernel |
| `--token-file` | The drone's token, a file of mode 0600; its account needs the profile `massmail:eventSink` |
| `--queue-url` | The SQS queue; `--region` if it cannot be read from the URL |
| `--wait` | Long-poll time per receive, 0 to 20 seconds (default 20) |
| `--foreign` | What to do with events without the tag, `keep` (default) or `delete` |
| `--once` | One receive, then stop (for a timer instead of a service) |
| `--dry-run FILE` | Reads queue message bodies from a file (a JSON array of strings, or one per line) and prints the `recordEvent` calls it would make; no network, no keys. [`examples/ses-events.jsonl`](../../examples/ses-events.jsonl) is a sample |

AWS keys come from `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and optionally
`AWS_SESSION_TOKEN`. The key needs `sqs:ReceiveMessage` and `sqs:DeleteMessage` on the queue and
nothing else. The reader never prints a key or the token.

Exit codes: 0 done, 2 wrong use, 3 the kernel refused the drone's access.

**Planned:** the AWS keys are read from a file given by path (mode 0600) instead of the
environment, and the reader uses the kernel's client library for drones.
