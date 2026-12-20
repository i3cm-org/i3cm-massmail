# 0007 — The module holds no credentials and opens no connection

- Status: accepted (since 0.2.0 the module has no drones of its own)
- Date: 2026-12-04

## Context

Sending mail needs SMTP or API credentials; reading provider events needs cloud keys. Module code runs inside the kernel for every tenant.

## Decision

1. The module only builds, checks and records, and has no drones of its own since 0.2.0. Sending is done by the drone of the `mail` module, which holds the mailbox's access; provider events are read by the drone of the module `mail-ses`, which holds a key for the queue.
2. Drones get their own accounts with only the profiles they need, and read their secrets from files or the environment of their own process.

## Alternatives considered

- **SMTP from the module:** credentials inside every tenant's module code.

## Consequences

A compromised mailing cannot leak credentials. Each drone is deployed and limited on its own.
