# A mailing, call by call

The sample in [`examples/club-invitation`](../../examples/club-invitation) from the first upload to
the approval, with `curl` and [`jq`](https://jqlang.github.io/jq/). It uses what is on `main`.

You need:

- a tenant with the modules `mail` and `massmail` ([operator](../operator/README.md));
- `SERVER`, the base URL of the kernel, and `TOKEN`, a token of an account with the profiles
  `massmail:author` and `mail:mailboxUser`;
- `TOKEN_PERSON`, a token of a person with `massmail:approver` (an agent cannot approve);
- `MAILBOX`, the id of a `mail:Mailbox` whose `smtpAccount` or `account` is the sender address.

```sh
cd examples/club-invitation
AUTH="Authorization: Bearer $TOKEN"
JSON="Content-Type: application/json"
op()     { curl -sS -X POST -H "$AUTH" -H "$JSON" -d "$2" "$SERVER/v1/modules/massmail/ops/$1"; }
upload() { curl -sS -X POST -H "$AUTH" --data-binary @"$1" "$SERVER/v1/uploads?single=1&mediaType=$2&filename=$(basename "$1")" | jq -r .id; }
```

Every answer is JSON. An error has `error_id`, `description` and a `hint` that names the next
step. The requests to `/v1/uploads`, `/v1/orders` and `/v1/rooms` are the kernel's; its
[API documentation](https://github.com/i3cm-org/i3cm-base/tree/main/docs/developer) describes
them in full.

## 1. The letterhead and its assets

The letterhead is an ordinary object, created with an order in the module's room. Its two assets
are created in the same order: each gets its file as content, names the letterhead in `ownerId`
and is linked to it.

```sh
ROOM=$(curl -sS -H "$AUTH" "$SERVER/v1/rooms" | jq -r .massmail)
LOGO=$(upload letterhead/logo.png image/png)
CSS=$(upload letterhead/style.css text/css)

LETTERHEAD=$(jq -n --arg room "$ROOM" --rawfile html letterhead/layout.html --rawfile txt letterhead/layout.txt '
  {room: $room, types: {"massmail:Letterhead": {name: "Example Club", html: $html, txt: $txt}}}' |
  curl -sS -X POST -H "$AUTH" -H "$JSON" -d @- "$SERVER/v1/objects" | jq -r .created.new)

jq -n --arg room "$ROOM" --arg lh "$LETTERHEAD" --arg logo "$LOGO" --arg css "$CSS" '
  {ops: [
    {op: "create", ref: "logo", room: $room, types: {"massmail:Asset": {ownerId: $lh, name: "logo.png", role: "asset"}}},
    {op: "content", id: "logo", upload: $logo},
    {op: "link", reference: "massmail:Asset.letterhead", from: "logo", to: $lh},
    {op: "create", ref: "css", room: $room, types: {"massmail:Asset": {ownerId: $lh, name: "style.css", role: "asset"}}},
    {op: "content", id: "css", upload: $css},
    {op: "link", reference: "massmail:Asset.letterhead", from: "css", to: $lh}
  ]}' | curl -sS -X POST -H "$AUTH" -H "$JSON" -d @- "$SERVER/v1/orders"
```

An asset of the mailing itself (an attachment for every mail, say) is made the same way with
`ownerId` the mailing, `role: "attachment"` and the reference `massmail:Asset.mailing`.

## 2. `createMailing`

```sh
MAILING=$(jq -n --arg mailbox "$MAILBOX" --arg lh "$LETTERHEAD" --rawfile body message.md '
  {name: "Annual meeting 2027", mailbox: $mailbox, letterhead: $lh,
   subject: "Einladung zum Jahrestreffen, {{ vorname }}",
   body: $body, format: "md",
   toColumns: ["to"], ccColumns: ["cc"]}' |
  curl -sS -X POST -H "$AUTH" -H "$JSON" -d @- "$SERVER/v1/modules/massmail/ops/createMailing" |
  tee /dev/stderr | jq -r .mailing)
```

```json
{"mailing": "<mailing id>", "fields": ["datum", "funktion", "nachname", "vorname"]}
```

`fields` are the columns the list must have. `toColumns` (or `to`) is required.

## 3. `loadRecipients`

```sh
LIST=$(upload recipients.csv text/csv)
op loadRecipients "{\"id\": \"$MAILING\", \"upload\": \"$LIST\", \"filename\": \"recipients.csv\"}"
```

```json
{"mailing": "<mailing id>", "rows": 2, "skipped": 0,
 "columns": ["to", "cc", "vorname", "nachname", "funktion", "datum"],
 "fields": ["datum", "funktion", "nachname", "vorname"]}
```

## 4. `preview`

```sh
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq '{subject, rcpt, bytes, warnings}'
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq -r .html > preview.html
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq -r .eml | base64 -d > preview.eml
```

Line 1 is the header of the list, so the first recipient is line 2. Without `line` the first
loaded line is taken; `"row": {"to": "x@example.org", …}` previews values of your own.

## 5. `renderBatch` and `progress`

```sh
while :; do
  r=$(op renderBatch "{\"id\": \"$MAILING\"}"); echo "$r" >&2
  [ "$(echo "$r" | jq -r .left)" = 0 ] && break
  echo "$r" | jq -e .error_id >/dev/null && break   # stop on an error
done
op progress "{\"id\": \"$MAILING\"}"
```

```json
{"mailing": "<mailing id>", "rendered": 2, "failed": 0, "left": 0}
{"mailing": "<mailing id>", "status": "draft", "rows": 2,
 "deliveries": {"pending": 0, "rendered": 2, "renderFailed": 0, "queued": 0, "sent": 0, "failed": 0, "cancelled": 0}}
```

A row that could not be built is `renderFailed` and carries the reason in `renderError`; list
them with the filter:

```sh
curl -sS -H "$AUTH" --get "$SERVER/v1/types/massmail:Delivery/objects" \
  --data-urlencode "where=@massmail:renderFailed and mailingId = '$MAILING'"
```

Nothing can be approved while one row fails. Fix the template, the assets or the list (a new list
needs a new mailing) and build again.

## 6. `approve`

A person checks the previews and the number of mails and approves with that number. The call
uses the person's token:

```sh
curl -sS -X POST -H "Authorization: Bearer $TOKEN_PERSON" -H "$JSON" \
  -d "{\"id\": \"$MAILING\", \"count\": 2}" "$SERVER/v1/modules/massmail/ops/approve"
```

```json
{"mailing": "<mailing id>", "queued": 2, "left": 0, "approved": 2}
```

With more than 500 mails, repeat the call (now `count` is not needed) until `left` is 0. An agent
or drone gets `massmail.human_required`; a wrong number `massmail.count_mismatch`; a change since
building `massmail.changed`.

From here the sending drone takes over. To try the whole way without reaching the real
recipients, create the mailing with `"redirectTo": "you@example.org"`: every mail then goes to
that address only.

## 7. `cancel`

```sh
op cancel "{\"id\": \"$MAILING\"}"
```

```json
{"mailing": "<mailing id>", "cancelled": 2, "left": 0}
```

`cancelled` counts the deliveries stopped by this call; repeat while `left` is above 0. Mails the
drone already sent stay sent.

## The sending drone's calls

A sending drone holds `massmail:dispatcher` and the SMTP access of the mailbox. `DRONE` is its
token:

```sh
D="Authorization: Bearer $DRONE"
# what is ready to send
curl -sS -H "$D" --get "$SERVER/v1/types/massmail:Delivery/objects" --data-urlencode "where=@massmail:readyToSend"
# one mail: the message (base64), the envelope recipients, the mailbox
curl -sS -X POST -H "$D" -H "$JSON" -d '{"id": "<delivery id>"}' "$SERVER/v1/modules/massmail/ops/sendJob"
# the report: sent, failed, or retry (try again later)
curl -sS -X POST -H "$D" -H "$JSON" -d '{"id": "<delivery id>", "status": "sent", "smtpResponse": "250 2.0.0 OK"}' \
  "$SERVER/v1/modules/massmail/ops/sent"
```

```json
{"eml": "<base64>", "rcpt": ["anna@example.org"], "mailbox": "<mailbox id>", "messageId": "<message id>"}
{"delivery": "<delivery id>", "status": "sent", "sendAttempts": 1}
```

A drone that works several deliveries at once takes them with a lock of the kernel first, so
that two workers do not send the same mail.

## An event by hand

What the event reader does for every SES report, with the token of an account that holds
`massmail:eventSink`:

```sh
curl -sS -X POST -H "Authorization: Bearer $EVENTS" -H "$JSON" \
  -d '{"delivery": "<delivery id>", "kind": "bounce", "subType": "Permanent", "eventKey": "example-1",
       "recipients": ["anna@example.org"], "diagnostic": "550 5.1.1 user unknown"}' \
  "$SERVER/v1/modules/massmail/ops/recordEvent"
```

```json
{"event": "<event id>", "delivery": "<delivery id>", "outcome": "bounced"}
```

The same `eventKey` again answers `{"event": …, "delivery": …, "duplicate": true}`.

## Next milestone

**Planned (next milestone):** the flow of steps 1 to 5 stays, with these changes: `loadRecipients` is repeated until `left` is 0; `createMailing` no longer takes `onBehalfOf`; `preview` returns no `.eml` and no `rcpt`; restarting the render is a call of its own; `progress` counts the new states.
`approve` then starts the hand-over to the `mail` module in the approver's identity, and the calls
of the sending drone and `recordEvent` are gone
([operations](operations.md#planned-interface-next-milestone)).
