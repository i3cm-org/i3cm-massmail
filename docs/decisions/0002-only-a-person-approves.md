# 0002 — Only a person approves a mailing

- Status: accepted
- Date: 2026-12-05

## Context

Agents prepare mailings well: they load lists, write templates, check every row. Sending hundreds of mails cannot be taken back, and a mistake reaches real people.

## Decision

1. Nothing is queued or handed over for sending before a `massmail:Approval` exists.
2. `approve` is accepted only from an account of a person; agents and drones are refused, even with the right to approve.
3. The approval is created in the approver's identity, so the right to create it is the right to approve, and the kernel's history shows who approved.
4. A mailing can require four eyes: then its author may not approve it. The author is the account in `createdBy`, which every create must name as the caller, and the account the kernel records as the creator; a mailing that names no author is not approved with four eyes.

## Alternatives considered

- **Approval as a status anyone with write may set:** an agent with write could release a mailing.
- **No approval for small mailings:** the size is not what makes a mistake harmless.

## Consequences

Agents can do all the preparation but never the release. The module tells persons from agents by the type of the account: an agent working with the token of a person acts as that person, which only the tenant can prevent. A person must be available for every mailing; tests use `redirectTo` to one address before the real approval.
