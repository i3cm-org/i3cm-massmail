# 0006 — Provider events in a module of their own

- Status: accepted (built here: the events and the event reader have left this module; `mail-ses` is a module of its own, in its own repository)
- Date: 2026-12-05

## Context

Amazon SES reports deliveries, bounces and complaints after sending. These reports concern every mail sent through SES, not only mails of a mailing, and they are specific to one provider.

## Decision

1. The events leave `massmail`. A new module, `mail-ses`, is built for them, with a type, an operation and a drone of its own; of the event reader here only the code that reads SES messages is carried over.
2. An event is an object of its own that refers to the `mail:Mail` it concerns; it is not a part of the mail, so the sent mail can stay unchanged.
3. `massmail` keeps only the tags it puts into the mails so that events can be matched; it does not depend on `mail-ses`.

## Alternatives considered

- **Events at the delivery of the mailing:** single mails would have no place for their events.
- **Events inside the `mail` module:** binds a general module to one provider.

## Consequences

Each provider gets its own small module. The events have left this module already; until `mail-ses` exists, nothing records them. A suppression list is not part of either module ([0013](0013-no-suppression-list-yet.md)).
