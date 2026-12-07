# 0012 — SVG images are refused

- Status: proposed (specified for the next milestone, not built)
- Date: 2026-12-06

## Context

The current implementation (on `main`) converts SVG images to PNG when it builds a mail. The `mail` module, which writes the message from the next milestone on, builds without SVG support and refuses an SVG in a letterhead and as an image part of a mail.

## Decision

1. The module builds without SVG support, like `mail`.
2. An SVG image, by media type or by the file ending `.svg`, makes its row fail when the mails are built (`renderFailed`). It therefore blocks the approval instead of failing when the mail is handed over.

## Alternatives considered

- **Keep converting SVG to PNG in the module:** mails of a mailing and single mails would be built with different abilities, against [0001](0001-one-function-builds-every-mail.md); a letterhead that works in a mailing would be refused in a single mail.

## Consequences

Logos and other graphics have to be provided as PNG or another raster format; the sample uses PNG. A mailing that works today with an SVG image stops building after the update, with an error at every row that names the image.
