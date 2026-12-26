# A mailing, call by call

The sample in [`examples/club-invitation`](../../examples/club-invitation) from the first upload to
the hand-over to the `mail` module, with `curl` and [`jq`](https://jqlang.github.io/jq/). The
module prepares one finished mail per row at `mail`, a person approves, and the mails get their
order to send. **From step 7 on `mail` sends real mails**; to try it, create the mailing with
`"redirectTo"` set to an address of your own (step 2), so that no mail reaches `example.org`.

You need:

- a tenant with the modules `mail`, `tasks` and `massmail` ([operator](../operator/README.md));
- `SERVER`, the base URL of the kernel, and `TOKEN`, a token of an account with the profiles
  `massmail:author` and `mail:mailboxUser`;
- `TOKEN_PERSON`, a token of a person with `massmail:approver` and `mail:mailboxUser` (an agent
  cannot approve);
- `MAILBOX`, the id of a `mail:Mailbox` whose `sendFrom`, `smtpAccount` or `account` (the first
  that is set) is the sender address;
- the operations drone, which does the work in portions (preparing a longer list, handing over,
  discarding, ending). To do its steps by hand instead, as this page shows, `TOKEN_OPS`: a token
  of an account with `massmail:preparer` and `massmail:handover` in the room `massmail`. With the
  drone running, leave the loops with `TOKEN_OPS` out and follow the mailing with `progress`.

```sh
cd examples/club-invitation
AUTH="Authorization: Bearer $TOKEN"
JSON="Content-Type: application/json"
op()     { curl -sS -X POST -H "$AUTH" -H "$JSON" -d "$2" "$SERVER/v1/modules/massmail/ops/$1"; }
# the same as the person who approves, and as the account that does the drone's steps
pop()    { curl -sS -X POST -H "Authorization: Bearer $TOKEN_PERSON" -H "$JSON" -d "$2" "$SERVER/v1/modules/massmail/ops/$1"; }
dop()    { curl -sS -X POST -H "Authorization: Bearer $TOKEN_OPS" -H "$JSON" -d "$2" "$SERVER/v1/modules/massmail/ops/$1"; }
# a file through an upload token of the kernel; prints the pickup ticket (tk_…), fails on an error
upload() {
  t=$(curl -fsS -X POST -H "$AUTH" "$SERVER/v1/upload-tokens") || return 1
  curl -fsS -X POST -H "Authorization: Upload $(echo "$t" | jq -r .token)" -H "X-Filename: $(basename "$1")" \
    --data-binary @"$1" "$(echo "$t" | jq -r .url)?single=1&mediaType=$2" | jq -er .ticket
}
# a step of the drone by hand, until more is false; repeats on a passing conflict
steps() {
  while :; do
    r=$(dop "$1" "{\"id\": \"$MAILING\"}"); echo "$r" >&2
    case "$(echo "$r" | jq -r '.error_id // empty')" in
      version.changed|lock.held|order.retry|tenant.busy) continue ;;   # repeat the same call
      "") [ "$(echo "$r" | jq -r .more)" = true ] || break ;;
      *) break ;;   # any other error: stop and read it
    esac
  done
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
subject marked `[TEST to …]`. It cannot be added after the approval, and adding it after the
preparation asks for a new preparation.

### Attachment for every mail

The sample has none. A file attached to every mail is an asset of the mailing with `role`
`attachment`, created in one order: the asset names the mailing in `ownerId`, gets the file as
content and is linked to the mailing. The recipient sees the file name of the content. Add it
while the mailing is a draft, before step 3 (added later, the mailing counts as changed and is
prepared anew):

```sh
AGENDA=$(upload /path/to/agenda.pdf application/pdf)
jq -n --arg room "$ROOM" --arg m "$MAILING" --arg t "$AGENDA" '
  {ops: [
    {op: "create", ref: "att", room: $room, types: {"massmail:Asset": {ownerId: $m, name: "agenda.pdf", role: "attachment"}}},
    {op: "content", id: "att", ticket: $t},
    {op: "link", reference: "massmail:Asset.mailing", from: "att", to: $m}
  ]}' | curl -sS -X POST -H "$AUTH" -H "$JSON" -d @- "$SERVER/v1/orders"
```

Every mail then carries the file; it counts towards the size of each mail. A file per recipient is
an asset of `role` `file` named in the `attachmentColumn` ([templates](templates.md)).

## 3. `acceptList`

```sh
LIST=$(upload recipients.csv text/csv)
op acceptList "{\"id\": \"$MAILING\", \"upload\": \"$LIST\", \"filename\": \"recipients.csv\"}"
```

```json
{"mailing": "<mailing id>", "list": "<list id>", "state": "checked", "prepared": true}
```

The list is now an object of its own (`massmail:RecipientList`) the mailing points to. The sample
has two rows, so it is prepared within the call: the module built both mails as finished messages
and created them at `mail`, in the mailbox of the mailing, each with the part
`massmail:Recipient`. Nothing is sent: the mails have no order to send. The holders of
`massmail:approver` have the task `approve`.

A list of more than 25 rows (or more than 256 KiB) is only taken in: the answer is
`{…, "state": "preparing", "prepared": false}`, and the operations drone prepares it in portions
(see 5). A list with an error as a whole is taken in as well: `state` is `prepare_failed`, and
`progress` names the cause in `preparing.listError`, for example
`massmail.missing_columns: the list lacks the column(s) datum; …`. Call `acceptList` again with a
corrected list. A small list whose preparation fails for another cause (a broken template, say) is
taken in too: the answer is `{…, "state": "preparing", "prepared": false}`, and the drone does
the work and reports the error.

`loadRecipients` is another name for the same operation.

## 4. `preview`

```sh
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq '{subject, to, cc, bcc, attachments, size, warnings}'
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq -r .html > preview.html
op preview "{\"id\": \"$MAILING\", \"line\": 2}" | jq -r .text
```

`images` lists the inline images (`cid`, `filename`, `mediaType`, `bytes`); `size` is the size
the `mail` module counts (the base64 length of all parts), compared with `maxMailSizeKb`.
`preview` stores nothing and works on a draft as well.

Line 1 is the header of the list, so the first recipient is line 2. Without `line` the first
row is taken; `"row": {"to": "x@example.org", …}` previews values of your own. For a row that
cannot be built, `preview` answers the error of that row.

## 5. `progress`, and a longer list

```sh
op progress "{\"id\": \"$MAILING\"}"
```

```json
{"mailing": "<mailing id>", "state": "checked", "frozen": false, "open": true,
 "list": "<list id>",
 "preparing": null,
 "prepared": {"at": "2026-12-24T10:00:02Z", "total": 2, "skippedRows": 0, "errorRows": 0,
              "fingerprint": "<sha256>"},
 "discarding": null, "approved": null, "handOver": null, "stopping": null, "closed": null,
 "progress": {"mailingId": "<mailing id>", "job": "prepare", "done": 2, "total": 2,
              "at": "2026-12-24T10:00:02Z"},
 "rows": [], "rowsMore": false,
 "task": {"kind": "approve", "role": "massmail:approver", "status": "open",
          "subject": "approve · 2", "assignees": []}}
```

`state` is the state of the mailing; it follows from the subtypes attached to it, and the fields
`preparing` to `closed` show them. The number to approve is `prepared.total` less
`prepared.skippedRows`.

- With rows that could not be built the state is `checked_with_errors`, `prepared.errorRows`
  counts them, `rows` lists them with their error, and the author has the task `fix_rows`.
  Nothing can be approved then. Leave them out with `skip` (below), or discard the prepared mails
  and take a corrected list in (step 9).
- A row the author does not want to send to is left out with
  `POST /v1/modules/massmail/ops/skip` and `{"id": "<mailing id>", "line": 3, "reason": "by post"}`:
  its mail is deleted, `rows` shows it with `skipped`, and `prepared.skippedRows` counts it. `unskip`
  with the same `id` and `line` builds its mail again. Both change `prepared.fingerprint`.
- A change of the template, the mailbox, the letterhead, the list or an asset after the
  preparation makes the state `changed`, with the task `prepare_again` for the author: discard
  with `then: "prepare"` (step 9).

### A longer list: the preparation, by the drone or by hand

A list that was not prepared within `acceptList` is prepared by the operations drone, which calls
`stepPrepare` portion by portion; follow it with `progress` until `state` is no longer
`preparing`. Without the drone, the account with `massmail:preparer` runs the same loop by hand:

```sh
steps stepPrepare
```

A list of 60 rows gives these answers, one per portion of 25 rows (a portion ends earlier once
its mails reach 8 MiB or 4 seconds have passed since the call began, then there are more
portions):

```json
{"more": true, "tx": "", "portion": 1, "progress": {"done": 25, "total": 60}}
{"more": true, "tx": "", "portion": 1, "progress": {"done": 50, "total": 60}}
{"more": false, "tx": "", "portion": 1, "progress": {"done": 60, "total": 60}}
```

`tx` is always empty. `portion` counts the portions of one run of the drone, which numbers its
calls (`"portion": 2`, `3`, …); a call by hand without `portion` starts a run each time, so it
answers 1. Each portion is written completely or not at all; a portion that lost a race with
another write is simply repeated. The mails of the portions already written are visible at `mail`
while the preparation still runs.

An error of the list as a whole ends the loop with `more: false` and `listError`:

```json
{"more": false, "tx": "", "portion": 1, "progress": {"done": 0, "total": 0},
 "listError": "massmail.missing_columns: the list lacks the column(s) datum; add them, or change the template and the column settings"}
```

Any other error (a broken template, say) comes back as the error of the call. The drone reports
such a failure to the kernel, which counts the attempts; after the third the mailing shows
`prepare_failed` and is listed for the administrators.

To stop a running preparation, the author calls `discard` (step 9).

## 6. `approve`

A person checks the previews and the number of mails and approves with that number and the
fingerprint of the prepared mails as `progress` (`prepared.fingerprint`) and `preview` showed it.
A client should always send the fingerprint: it binds the approval to exactly the mails shown,
also when rows were left out and taken in again at the same number. The call uses the person's
token:

```sh
pop approve "{\"id\": \"$MAILING\", \"count\": 2, \"fingerprint\": \"<sha256>\"}"
```

```json
{"mailing": "<mailing id>", "approval": "<approval id>", "state": "handing_over"}
```

An agent or drone gets the kernel's `operation.human_only` (the operation is for persons only; the
module's own check answers `massmail.human_required`); a wrong number `massmail.count_mismatch`;
another fingerprint `massmail.fingerprint_mismatch`; a
change since the preparation `massmail.changed`; faulty rows `massmail.render_failed_rows`; with
`fourEyes` the author `massmail.four_eyes`. The approval sends nothing. It records who approved,
the number and the fingerprint of the prepared mails, and from now on the mailing and its list do
not change any more.

## 7. `stepHandOver`

The operations drone gives the mails their order to send, up to 50 per portion (fewer once 3
seconds of the call are spent). By hand:

```sh
steps stepHandOver
```

```json
{"more": false, "tx": "", "portion": 1, "progress": {"done": 2, "total": 2}}
```

Each mail now carries `mail:SendOrder`, and `mail` sends it; a row left out has no mail. The mails
are the `mail:Mail` objects in the mailbox with `campaign` the id of the mailing and `campaignKey`
the line of the row. `progress` now shows:

```json
{"mailing": "<mailing id>", "state": "sending", …,
 "approved": {"at": "2026-12-24T10:05:00Z"}, "handOver": null,
 "progress": {"mailingId": "<mailing id>", "job": "handover", "done": 2, "total": 2, "at": "…"},
 "task": null}
```

How many mails are sent so far is at `mail`. Once no mail of the mailing carries the order any
more, the module's hourly check closes the mailing, up to an hour later:

```json
{"mailing": "<mailing id>", "state": "closed", "open": false, …,
 "closed": {"at": "2026-12-24T11:00:03Z", "reason": "sent", "mails": 2, "handed": 2, "sent": 2,
            "failed": 0, "cancelled": 0, "skippedRows": 0, "errorRows": 0},
 "task": {"kind": "closed", "role": "massmail:author", "status": "open",
          "subject": "closed · sent", "assignees": ["<account of the author>"]}}
```

`sent` means handed to the SMTP server of the mailbox, not delivered to the recipient.

The author looks at the numbers and confirms the closing task. The task cannot be set done
directly; only this call ends it:

```sh
op confirmClose "{\"id\": \"$MAILING\"}"
```

```json
{"mailing": "<mailing id>", "closedAt": "2026-12-24T11:20:00Z", "closedBy": "<account of the author>"}
```

The task is gone, and the next hourly check freezes the mailing. Before the mailing is closed the
call answers `massmail.not_closed`.

## 8. `stop`, `resume`, and ending

The author, or a person with `massmail:approver`, stops an approved mailing that is not closed:

```sh
pop stop "{\"id\": \"$MAILING\"}"
```

```json
{"mailing": "<mailing id>", "state": "stopped"}
```

The module pauses the campaign of the mailing at `mail` in the same call: nothing more goes out.
What was sent before stays sent. To go on:

```sh
pop resume "{\"id\": \"$MAILING\"}"     # {"mailing": "<mailing id>", "state": "sending"}
```

To end the mailing for good:

```sh
pop stop "{\"id\": \"$MAILING\", \"final\": true}"   # {"mailing": "<mailing id>", "state": "ending"}
```

An ending is not undone. The operations drone now withdraws the mails not yet sent, one section
of the campaign per call, and closes the mailing. By hand:

```sh
steps stepCancel
```

```json
{"more": false, "tx": "", "cancelled": 1}
```

```json
{"mailing": "<mailing id>", "state": "closed", "open": false, …,
 "closed": {"at": "…", "reason": "ended", "mails": 2, "handed": 2, "sent": 1, "failed": 0,
            "cancelled": 1, "skippedRows": 0, "errorRows": 0}}
```

`stop` before the approval, or after the close, answers `massmail.not_stoppable`.

Stopping is also possible without the operation: attaching the subtype `massmail:Stopping` to the
mailing with an order of the kernel does the same, and detaching it resumes.

```sh
jq -n --arg m "$MAILING" --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" '
  {ops: [{op: "attach", id: $m, type: "massmail:Stopping", values: {at: $at}}]}' |
  curl -sS -X POST -H "Authorization: Bearer $TOKEN_PERSON" -H "$JSON" -d @- "$SERVER/v1/orders"
```

## 9. `discard`

Before the approval, the prepared mails are removed again with `discard`. `then` says what
follows: `draft` (default), `prepare` (prepare anew, after a change) or `delete` (delete the
mailing).

```sh
op discard "{\"id\": \"$MAILING\", \"then\": \"draft\"}"
```

```json
{"mailing": "<mailing id>", "state": "discarding"}
```

With `then: "delete"` the caller needs the right to delete the mailing as well. The operations
drone removes the mails, up to 25 per call. By hand:

```sh
steps stepDiscard
```

```json
{"more": true, "tx": "", "portion": 1, "phase": "mails"}
{"more": false, "tx": "", "portion": 1, "phase": "done", "then": "draft"}
```

The same calls first cancel the campaign at `mail` and, where mails are still counted in the send
window of the mailbox, release them; an answer with `more: true` then names `phase: "cancel"` or
`phase: "release"`.

The mailing is a draft again and keeps its list: take a corrected list in with `acceptList`, or
call `prepare` to prepare the same list again. With `then: "prepare"` the last step starts the
new preparation itself. An approved mailing is not discarded (`massmail.approved`); it is stopped
and ended (step 8).

## 10. Delete

A draft without prepared mails is deleted with the kernel's `DELETE`, by an account with
`massmail:author`:

```sh
curl -sS -X DELETE -H "$AUTH" "$SERVER/v1/objects/$MAILING"
```

Its list, its progress object and its assets go with it. A mailing with prepared mails refuses
(`massmail.has_deliveries`): use `discard` with `then: "delete"`, which removes the mails and the
campaign at `mail` first. An approved mailing is never deleted (`massmail.mailing_fixed`): it is
the record of what was sent, and it is frozen after its close. The approval stays as a record in
every case.
