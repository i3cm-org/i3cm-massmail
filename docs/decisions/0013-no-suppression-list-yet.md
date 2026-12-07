# 0013 — No suppression list yet

- Status: proposed (open: what is recorded here is that the question is not decided)
- Date: 2026-12-06

## Context

The provider reports addresses that bounced permanently or whose owners complained. Writing to them again harms the sender. The current implementation (on `main`) has the filters `bounced` and `complained` on deliveries, but no list of addresses and no check against one. With the events in a module of their own ([0006](0006-provider-events-in-their-own-module.md)), the data for such a list no longer lives here.

## Decision

1. This module keeps no suppression list. Nothing holds a mailing or a row back because an address bounced or complained before.
2. The data a list would start from are the recorded events with the outcome `bounced` or `complained`. The events module provides them, blocks no address and stops no sending.
3. Where a suppression list belongs, who maintains it and which step enforces it is open.

## Alternatives considered

- **A list in this module, checked when recipients are loaded:** covers mailings only; single mails to the same address would still go out.
- **A list in the events module:** binds a rule about sending to one provider's module.

## Consequences

Until this is decided, whoever prepares a mailing has to take bounced and complaining addresses out of the list by hand, or mark them in the skip column.
