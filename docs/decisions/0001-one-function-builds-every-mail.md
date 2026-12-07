# 0001 — One function builds every mail

- Status: accepted (built: the module uses the feature `merge` of `i3cm-text`; the copy in `vendor/` is gone)
- Date: 2026-12-05

## Context

Mails are built in several places: single mails and drafts of the `mail` module, and the mails of a mailing here. Each place that renders Markdown, inlines stylesheets, embeds images and writes MIME on its own makes mails that look and behave differently, and every security fix (active content, remote references) has to be made several times.

## Decision

1. Every mail is built by one function of the kernel crate `i3cm-text` (`compose`): body in Markdown, text or HTML, optionally framed by a letterhead, to the HTML and text parts, then to the finished message.
2. The module fills its template per row with the mail merge of the same crate (feature `merge`, which builds on `compose`); it has no rendering or MIME code of its own.
3. Until the kernel carries that function, the module uses an early version of the same code, copied into `vendor/`; the copy goes away with the switch.

## Alternatives considered

- **Own rendering in the module:** fastest to start, but two code paths for the same mail.
- **A rendering service:** a separate process for every build, with its own deployment, for work that is a pure function.

## Consequences

Mails of a mailing and single mails look the same. Fixes land once. The module depends on the kernel version that carries the function; the copy in `vendor/` is a known, temporary exception.
