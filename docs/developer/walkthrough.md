# A mailing, call by call

The sample in [`examples/club-invitation`](../../examples/club-invitation) from the first upload to
the approval, with `curl` and [`jq`](https://jqlang.github.io/jq/). It uses what is built; the
hand-over to the `mail` module after the approval is not built yet, so nothing is sent.

You need:

- a tenant with the modules `mail` and `massmail` ([operator](../operator/README.md));
- `SERVER`, the base URL of the kernel, and `TOKEN`, a token of an account with the profiles
  `massmail:author` and `mail:mailboxUser`;
- `TOKEN_PERSON`, a token of a person with `massmail:approver` (an agent cannot approve);
- `MAILBOX`, the id of a `mail:Mailbox` whose `sendFrom`, `smtpAccount` or `account` (the first
  that is set) is the sender address.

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
r=$(op loadRecipients "{\"id\": \"$MAILING\", \"upload\": \"$LIST\", \"filename\": \"recipients.csv\"}")
echo "$r"
# the first call creates at most 40 rows; the following calls, without upload, the next 40
while [ "$(echo "$r" | jq -r .left)" != 0 ]; do
  r=$(op loadRecipients "{\"id\": \"$MAILING\"}"); echo "$r"
  echo "$r" | jq -e .error_id >/dev/null && break   # stop on an error
done
```

```json
{"mailing": "<mailing id>", "rows": 2, "loaded": 2, "left": 0, "skipped": 0,
 "columns": ["to", "cc", "vorname", "nachname", "funktion", "datum"],
 "fields": ["datum", "funktion", "nachname", "vorname"]}
```

The sample has two rows, so one call loads them. With a longer list, `rows` is the total,
`loaded` the rows created so far; until `left` is 0 the address columns, `skipColumn` and
`attachmentColumn` cannot change and `renderBatch` answers `massmail.loading`. Rows are numbered
(`seq`) with rows that name no per-row file first, then by file, then by line.

## 4. `preview`

```sh
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq '{subject, to, cc, bcc, attachments, size, warnings}'
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq -r .html > preview.html
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq -r .text
```

`images` lists the inline images (`cid`, `filename`, `mediaType`, `bytes`); `size` is the size
the `mail` module counts (the base64 length of all parts), compared with `maxMailSizeKb`. There is
no finished message: `mail` writes it at the hand-over.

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
{"mailing": "<mailing id>", "status": "draft", "rows": 2, "loaded": 2, "checked": 2,
 "deliveries": {"pending": 0, "rendered": 2, "renderFailed": 0, "failed": 0}}
```

Each call checks at most 25 rows and stores no message; `left` is the number of rows still to
check. After a change of the template, the letterhead, an asset or the mailbox the next calls
answer `{"restarted": true, "reset": …, "left": …}` while they set the rows back, with `left`
again the rows still to check; the loop above simply goes on until every row is checked again.

A row that could not be checked is `renderFailed` and carries the reason in `renderError`; list
them with the filter:

```sh
curl -sS -H "$AUTH" --get "$SERVER/v1/types/massmail:Delivery/objects" \
  --data-urlencode "where=@massmail:renderFailed and mailingId = '$MAILING'"
```

Nothing can be approved while one row fails. Fix the template or the assets and check again. A
row itself cannot be changed: rows are written by the module only (`massmail.module_only`), so a
mistake in the list needs a new mailing with a corrected list.

## 6. `approve`

A person checks the previews and the number of mails and approves with that number. The call
uses the person's token:

```sh
curl -sS -X POST -H "Authorization: Bearer $TOKEN_PERSON" -H "$JSON" \
  -d "{\"id\": \"$MAILING\", \"count\": 2}" "$SERVER/v1/modules/massmail/ops/approve"
```

```json
{"mailing": "<mailing id>", "approved": 2}
```

The call is made once. An agent or drone gets `massmail.human_required`; a wrong number
`massmail.count_mismatch`; a change since checking `massmail.changed`. The approval queues
nothing: the hand-over to `mail` is planned. To try a mailing without reaching the real
recipients, create it with `"redirectTo": "you@example.org"`: every mail then goes to that
address only.

## 7. `cancel`

```sh
op cancel "{\"id\": \"$MAILING\"}"
```

```json
{"mailing": "<mailing id>", "status": "cancelled"}
```

`cancel` writes only the status of the mailing; the rows keep theirs.

## Next milestone

**Planned (next milestone):** the flow of steps 1 to 7 stays, with these changes: `approve` then
starts the hand-over to the `mail` module in the approver's identity (`sendBatch`), and `cancel`
is repeated while `more` is true to cancel the mails already handed over
([operations](operations.md#planned-interface-next-milestone)).
