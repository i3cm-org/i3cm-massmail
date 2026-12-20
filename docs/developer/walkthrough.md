# A mailing, call by call

The sample in [`examples/club-invitation`](../../examples/club-invitation) from the first upload to
the hand-over to the `mail` module, with `curl` and [`jq`](https://jqlang.github.io/jq/). The
approval creates a generator that hands the mails over once a minute in the approver's identity;
step 7 also shows the loop by hand. **From step 6 on real mails are queued at `mail`**, which
sends them; to try it, create the mailing with `"redirectTo"` set to an address of your own
(step 2), so that no mail reaches `example.org`.

You need:

- a tenant with the modules `mail` and `massmail` ([operator](../operator/README.md));
- `SERVER`, the base URL of the kernel, and `TOKEN`, a token of an account with the profiles
  `massmail:author` and `mail:mailboxUser`;
- `TOKEN_PERSON`, a token of a person with `massmail:approver` (an agent cannot approve),
  `mail:mailboxUser` and `mail:importer` or `mail:clerk`
  ([rights](operations.md#rights-the-approver-needs); `mail` 0.13.6 or later): that person also
  hands the mails over and cancels them at `mail`;
- `MAILBOX`, the id of a `mail:Mailbox` whose `sendFrom`, `smtpAccount` or `account` (the first
  that is set) is the sender address.

```sh
cd examples/club-invitation
AUTH="Authorization: Bearer $TOKEN"
JSON="Content-Type: application/json"
op()     { curl -sS -X POST -H "$AUTH" -H "$JSON" -d "$2" "$SERVER/v1/modules/massmail/ops/$1"; }
# a file through an upload token of the kernel; prints the pickup ticket (tk_…), fails on an error
upload() {
  t=$(curl -fsS -X POST -H "$AUTH" "$SERVER/v1/upload-tokens") || return 1
  curl -fsS -X POST -H "Authorization: Upload $(echo "$t" | jq -r .token)" -H "X-Filename: $(basename "$1")" \
    --data-binary @"$1" "$(echo "$t" | jq -r .url)?single=1&mediaType=$2" | jq -er .ticket
}
```

Every answer is JSON. An error has `error_id`, `description` and a `hint` that names the next
step. The requests to `/v1/upload-tokens`, the upload address it names, `/v1/orders` and `/v1/rooms` are the kernel's; its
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
    {op: "content", id: "logo", ticket: $logo},
    {op: "link", reference: "massmail:Asset.letterhead", from: "logo", to: $lh},
    {op: "create", ref: "css", room: $room, types: {"massmail:Asset": {ownerId: $lh, name: "style.css", role: "asset"}}},
    {op: "content", id: "css", ticket: $css},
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

`fields` are the columns the list must have, also a column that appears only in a condition
(`funktion` in `{% if funktion %}`); its cells may be empty. Use `fields` as the header line of a
list of your own. `toColumns` (or `to`) is required.

To try the hand-over (step 7) without reaching the made-up recipients of the sample, add
`redirectTo: "<an address of your own>"` here: every mail then goes to that address only, its
subject marked `[TEST to …]`. It cannot be added after the approval.

### Attachment for every mail

The sample has none. A file attached to every mail is an asset of the mailing with `role`
`attachment`, created in one order: the asset names the mailing in `ownerId`, gets the file as
content and is linked to the mailing. The recipient sees the file name of the content. Add it
while the mailing is a draft, before step 5 (a later change sets the checked rows back):

```sh
AGENDA=$(upload /path/to/agenda.pdf application/pdf)
jq -n --arg room "$ROOM" --arg m "$MAILING" --arg t "$AGENDA" '
  {ops: [
    {op: "create", ref: "att", room: $room, types: {"massmail:Asset": {ownerId: $m, name: "agenda.pdf", role: "attachment"}}},
    {op: "content", id: "att", ticket: $t},
    {op: "link", reference: "massmail:Asset.mailing", from: "att", to: $m}
  ]}' | curl -sS -X POST -H "$AUTH" -H "$JSON" -d @- "$SERVER/v1/orders"
```

Every mail then carries the file; it counts towards the size of each mail, so fewer mails fit into
a package (with 120 KB, 12 of 20). A file per recipient is an asset of `role` `file` named in the
`attachmentColumn` ([templates](templates.md)).

## 3. `loadRecipients`

```sh
LIST=$(upload recipients.csv text/csv)
op loadRecipients "{\"id\": \"$MAILING\", \"upload\": \"$LIST\", \"filename\": \"recipients.csv\"}"
```

```json
{"mailing": "<mailing id>", "prepare": {"state": "none"}, "task": "attached"}
```

`loadRecipients` is called once. The sample has two rows, so it takes the short way: within the
call the module reads the list, creates both rows and checks both mails, and attaches the task
`approve` for the holders of `massmail:approver`. `prepare.state` `none` says there is nothing
left to prepare. A list of more than 25 rows (or more than 256 KiB) is only taken in: the answer
is `{"mailing": …, "prepare": {"state": "working", "phase": "list", "since": …}}`, and the
operations drone of i3cm-drones prepares it in portions (see 5). A list with an error is taken in
as well: `prepare.state` is `failed`, and `prepare.error` names the cause by line number and
column, for example `{"error_id": "massmail.missing_columns", "description": "the list lacks the
column(s) datum; …"}`; call `loadRecipients` again with a corrected list.

Rows are numbered (`seq`) with rows that name no per-row file first, then by file, then by line.
While the rows are being created the address columns, `skipColumn` and `attachmentColumn` cannot
change.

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

## 5. `progress`, and a longer list

```sh
op progress "{\"id\": \"$MAILING\"}"
```

```json
{"mailing": "<mailing id>", "status": "draft", "rows": 2, "loaded": 2, "checked": 2,
 "handedSeq": 0, "handed": 0, "dispatcher": null,
 "deliveries": {"pending": 0, "rendered": 2, "renderFailed": 0, "failed": 0},
 "checkFailed": 0, "failedRows": 0, "prepare": {"state": "none"},
 "task": {"state": "approve", "subject": "approve · 2", "role": "massmail:approver"}}
```

The check stores no message. A change of the template, the recipients, the mailbox or the
letterhead afterwards turns the task into `check_needed` for the author; `prepare` asks for the
new check. With rows that failed the task is `rows_failed`, for the author.

A row that could not be checked is `renderFailed` and carries the reason in `renderError`; list
them with the filter:

```sh
curl -sS -H "$AUTH" --get "$SERVER/v1/types/massmail:Delivery/objects" \
  --data-urlencode "where=@massmail:renderFailed and mailingId = '$MAILING'"
```

Nothing can be approved while one row fails. Fix the template or the assets and call `prepare`. A
row itself cannot be changed: rows are written by the module only (`massmail.module_only`), so a
mistake in the list needs a new mailing with a corrected list.

### A longer list: the preparation, by the drone or by hand

A list that did not take the short way is prepared by the operations drone of i3cm-drones, which
calls `stepPrepare` portion by portion; follow it with `progress` until `prepare.state` is `none`
(or `failed`). Without the drone, anyone who may write the mailing runs the same loop by hand:

```sh
while :; do
  r=$(op stepPrepare "{\"id\": \"$MAILING\"}"); echo "$r" >&2
  [ "$(echo "$r" | jq -r .more)" = true ] || break
done
```

A list of 60 rows gives these answers, one per portion (the first reads the list and creates 40
rows, the second the last 20, then 25, 25 and 10 rows are checked):

```json
{"mailing": "<mailing id>", "more": true, "prepare": {"state": "working", "phase": "load", "since": "2026-12-04T12:00:01Z"}}
{"mailing": "<mailing id>", "more": true, "prepare": {"state": "working", "phase": "check", "since": "2026-12-04T12:00:03Z"}}
{"mailing": "<mailing id>", "more": true, "prepare": {"state": "working", "phase": "check", "since": "2026-12-04T12:00:05Z"}, "rendered": 25, "failed": 0}
{"mailing": "<mailing id>", "more": true, "prepare": {"state": "working", "phase": "check", "since": "2026-12-04T12:00:07Z"}, "rendered": 25, "failed": 0}
{"mailing": "<mailing id>", "more": false, "prepare": {"state": "none"}, "rendered": 10, "failed": 0, "task": "attached"}
```

`phase` names the work the next portion does. A list that cannot be used ends in the error
state: the answer carries `more: false` and `prepare` `{"state": "failed", "error": {…}}`, and
`progress` shows the same. A portion that lost a race with another write (`version.changed`,
`order.retry`, `lock.held`) is simply repeated. When the mails must be checked again after a
change, `prepare` asks for it: up to 25 rows are checked within that call, more are left to the
drone or to the loop above.

## 6. `approve`

A person checks the previews and the number of mails and approves with that number. The call
uses the person's token:

```sh
curl -sS -X POST -H "Authorization: Bearer $TOKEN_PERSON" -H "$JSON" \
  -d "{\"id\": \"$MAILING\", \"count\": 2}" "$SERVER/v1/modules/massmail/ops/approve"
```

```json
{"mailing": "<mailing id>", "approved": 2, "dispatcher": "<account of the person>",
 "generator": "<generator id>"}
```

The call is made once. An agent or drone gets `massmail.human_required`; a wrong number
`massmail.count_mismatch`; a change since checking `massmail.changed`; a person who may not create
mails at the mailbox `massmail.not_sender`; with `fourEyes` the author `massmail.four_eyes`. The
approval queues nothing. It makes the person the mailing's `dispatcher`, the only account that
hands it over, records the fingerprints of the rows, against which every package is checked, and
creates a generator in the person's identity that calls `sendBatch` once a minute. With
`"autoSend": false` there is no generator, and the person calls `sendBatch` alone (step 7).

## 7. `sendBatch`

The generator hands over up to 20 rows a minute, in the person's identity, until every row is
handed over, and then removes itself. `progress` with `mails: true` shows how far it got and what
`mail` has sent; the mails count as far as the caller may read them, so the person asks:

```sh
PERSON="Authorization: Bearer $TOKEN_PERSON"
pop() { curl -sS -X POST -H "$PERSON" -H "$JSON" -d "$2" "$SERVER/v1/modules/massmail/ops/$1"; }
pop progress "{\"id\": \"$MAILING\", \"mails\": true}"
```

```json
{"mailing": "<mailing id>", "status": "approved", "rows": 2, "loaded": 2, "checked": 2,
 "handedSeq": 2, "handed": 2, "dispatcher": "<account of the person>",
 "deliveries": {"pending": 0, "rendered": 2, "renderFailed": 0, "failed": 0},
 "checkFailed": 0, "failedRows": 0,
 "mails": {"queued": 1, "sent": 1, "failed": 0, "cancelled": 0}}
```

The first run of the generator comes up to a minute after `approve`. The hand-over is done when
`handedSeq` equals `rows`, `mails.queued` is 0 and `progress` shows no `generator` any more.
`mails.sent` means handed to the SMTP server of the mailbox, not delivered to the recipient.

The person who approved may also hand the rows over without waiting, at most 20 per call, until
`more` is false; the generator may keep running beside it. Without a generator
(`autoSend: false`) this loop is the way:

```sh
send() { curl -sS -X POST -H "$PERSON" -H "$JSON" -d "{\"id\": \"$MAILING\"}" "$SERVER/v1/modules/massmail/ops/sendBatch"; }
while :; do
  r=$(send); echo "$r" >&2
  case "$(echo "$r" | jq -r '.error_id // empty')" in
    version.changed|lock.held|order.retry|tenant.busy) continue ;;   # repeat the same call
    "") [ "$(echo "$r" | jq -r .more)" = false ] && break ;;
    *) break ;;   # do not repeat; see below
  esac
done
```

```json
{"mailing": "<mailing id>", "status": "approved", "handed": 2, "existing": 0, "failed": 0,
 "handedSeq": 2, "rows": 2, "more": false,
 "results": [{"delivery": "<row id>", "line": 2, "seq": 1, "mail": "<mail id>", "messageId": "<…>"},
             {"delivery": "<row id>", "line": 3, "seq": 2, "mail": "<mail id>", "messageId": "<…>"}]}
```

Each mail is now a `mail:Mail` in the mailbox's room, with `campaign` the id of the mailing and
`campaignKey` the id of its row; `mail` and its sending drone send it. Before each package the
call checks the rows and the mailing's fingerprint against the approval and builds every mail
again; a change after the approval (also of a letterhead or an asset) stops it with
`massmail.changed` and nothing goes out. An error such as `module.timeout`,
`version.changed` or `order.retry` wrote nothing and the same call is repeated; which errors to
repeat is in
[operations](operations.md#rules-for-the-caller). A row `mail` refused is `failed`, with the
reason in `error`, and is found with the filter `handFailed`.

When the generator fails three times in a row, the kernel lets it rest: `handedSeq` in
`progress` stops moving, and `generatorState` says `resting`; within an hour the module's
hourly check gives the person the task `handover_stopped`. The person calls `sendBatch` by
hand; its error is the cause. A row that fails even alone with `"limit": 1` is given up (it
becomes `failed`, nothing is handed over for it):

```sh
pop sendBatch "{\"id\": \"$MAILING\", \"limit\": 1}"
pop sendBatch "{\"id\": \"$MAILING\", \"giveUp\": true}"
```

Then the generator is set going again. This call hands a package over itself, and the generator
runs again at its next full minute:

```sh
pop sendBatch "{\"id\": \"$MAILING\", \"resume\": true}"   # "resumed": true while rows are left
```

When every row is handed over and some failed, the person who approved has the task
`rows_not_handed`. Once the failed rows are looked at (filter `handFailed`), it ends with:

```sh
pop acknowledge "{\"id\": \"$MAILING\"}"   # {"mailing": …, "acknowledged": true, "task": "detached"}
```

## 8. `cancel`

The author, or the person who approved, stops the mailing; here the person who approved, who
can also cancel the mails at `mail` with any version of `mail` (see below):

```sh
pop cancel "{\"id\": \"$MAILING\"}"
```

```json
{"mailing": "<mailing id>", "status": "cancelled", "handedSeq": 2, "more": true}
```

The first `cancel` writes only the status of the mailing; the rows keep theirs. Nothing more is
handed over. **Mails of the mailing already queued at `mail` keep going out** until a further
`cancel` cancels them there; so call it again at once.
If a `sendBatch` runs at the same moment, `cancel` fails with `version.changed` or `order.retry`;
call it again.
`more` says that the pointer has moved, so mails may still be `queued` at `mail`, or that the
mailing still names a generator. While
the generator runs, its next run (within a minute) cancels them at `mail` and then removes it.
Do not wait for it: call `cancel` again until `more` is false; each further call cancels up to 50
mails at `mail`:

```sh
while :; do
  r=$(pop cancel "{\"id\": \"$MAILING\"}"); echo "$r" >&2
  case "$(echo "$r" | jq -r '.error_id // empty')" in
    version.changed|lock.held|order.retry|tenant.busy) continue ;;   # call again
    "") [ "$(echo "$r" | jq -r .more)" = false ] && break ;;
    *) break ;;   # any other error: stop and read it
  esac
done
```

```json
{"mailing": "<mailing id>", "status": "cancelled", "cancelled": 1, "more": false}
```

A further `cancel` needs, at `mail`, the right to create mails at the mailbox (`mail:importer` or
`mail:clerk`), the person who approved included; without it `mail` answers `mail.not_sender`, and
the stop itself stands. With `mail` before 0.15 only the person who approved (the dispatcher) can
cancel there, and an author gets `mail.not_campaign_dispatcher`; with `mail` 0.15 and later anyone
who may send from the mailbox and read the mailing ([known limits](operations.md#known-limits)). The
call that gets `more: false` also removes the generator, even a resting one.

What to expect: a stop holds back only what has not gone out yet. When the mailbox sends without
throttling, a whole package (up to 20 mails) may be sent before the stop reaches it. To be able to
hold back more, approve with `"autoSend": false` and hand over by hand with a small `limit`.

## 9. Delete

A mailing is deleted with the kernel's `DELETE`, by an account with `massmail:author`, once it
names no generator: after the last row is handed over, or after a stop once `cancel` answered
`more: false` (`progress` shows no `generator`). While it names one, deleting it is refused with
`massmail.mailing_fixed`.

```sh
curl -sS -X DELETE -H "$AUTH" "$SERVER/v1/objects/$MAILING"
```

Its rows and its assets go with it (they are parts of the mailing). The approval stays as a
record (it names the mailing in `mailingId`), and so do the mails at `mail`, which name the
mailing in `campaign`.

