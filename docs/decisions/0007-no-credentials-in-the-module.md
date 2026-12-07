# 0007 — The module holds no credentials and opens no connection

- Status: accepted
- Date: 2026-12-04

## Context

Sending mail needs SMTP or API credentials; reading provider events needs cloud keys. Module code runs inside the kernel for every tenant.

## Decision

1. The module only builds, checks and records. Sending is done by a drone that holds the mailbox's access; events are read by a drone that holds a key for the queue.
2. Drones get their own accounts with only the profiles they need, and read their secrets from files or the environment of their own process.

## Alternatives considered

- **SMTP from the module:** credentials inside every tenant's module code.

## Consequences

A compromised mailing cannot leak credentials. Each drone is deployed and limited on its own.
