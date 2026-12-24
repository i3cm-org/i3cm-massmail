# Templates and lists

How the subject, the body and the letterhead of a mailing are written, and what the recipient list
must look like. This describes what is built, version 0.4.0.

## Placeholders

`subject`, `body`, the own text part `text`, `preheader` and both parts of the letterhead are
[MiniJinja](https://docs.rs/minijinja) templates. The names are the column names of the recipient
list. A name must be a valid MiniJinja identifier (letters, digits and `_`, not starting with a digit); a column such as `E-Mail` or one with a space cannot be used as a placeholder, so rename it in the list.

| Write | Meaning |
|---|---|
| `{{ vorname }}` | The value of the column `vorname` in this row |
| `{% if funktion %} … {% endif %}` | The part in between only for rows where the column is not empty |
| `{% if a %} … {% else %} … {% endif %}` | One of two parts |

- **Every column a template names must exist in the list**, also one that appears only in a
  condition (`{% if funktion %}`). `createMailing` returns the names it found as `fields`; use
  them as the header line of the list. A list that lacks one is an error of the list as a whole
  (`massmail.missing_columns`): its preparation stops and the author gets the task `fix_list`. An
  empty cell is fine, a missing column is not.
- **A value never brings markup of its own.** In a Markdown body every punctuation character of a
  value is escaped, in an HTML body and in the letterhead `<`, `>`, `&` and quotes are. A cell
  `*Stern*` or `<b>Meier</b>` appears in the mail exactly as typed. The subject and the text part
  take values as they are.
- **Line breaks in a cell are kept.** When the list is read, `\r\n` and `\r` become `\n`, tabs
  become spaces, other control characters are removed and the value is trimmed. Where a value
  goes, the template decides what its line breaks do; in the subject a line break makes the row
  fail. Address cells are made one line before they are checked. Two filters help:
  `{{ value|oneline }}` joins the lines of a value with a space (for the subject, say), and
  `{{ value|br }}` writes each line break as `<br>` where the template writes HTML (an HTML body
  or the letterhead's `html`; elsewhere it leaves the value as it is).
- `placeholders: false` on the mailing takes `body` and `text` literally (for a body that contains
  `{{` itself). The subject and the letterhead are always filled.

## The body

`format` says what `body` is:

| `format` | Body | HTML part | Text part |
|---|---|---|---|
| `md` (default) | Markdown (CommonMark with tables, strikethrough and task lists) | Converted from the Markdown | Derived from the HTML, wrapped at `textWidth` (default 78) |
| `html` | HTML; with a letterhead only the content of `<body>` is used and what the `<head>` adds is kept | The body itself | Derived from the HTML |
| `txt` | Plain text | The text as HTML (blank line = paragraph, links clickable), only when there is a letterhead | The text itself |

`text` replaces the derived text part with one of your own. `parts: "text"` sends no HTML part at
all. `preheader` is a short text that mail programs show next to the subject.

## The letterhead

A `massmail:Letterhead` is the frame of every mail:

- `html`: a full HTML document that contains `{{ content }}` exactly where the body goes. It may
  use the columns of the list like the body does.
- `txt` (optional): the same for the text part, again with `{{ content }}`. Without it the text
  part has no frame.

A letterhead without `{{ content }}` is refused (`massmail.bad_template`).

A letterhead and its assets are part of the fingerprint of every mailing that uses it. Changing
them makes every mailing with that letterhead that is prepared and not yet approved `changed`: it
is prepared anew before it can be approved. An approved mailing is not touched: its mails are
finished messages at `mail`. For a new design while mailings wait for their approval, make a new
letterhead.

## Images, stylesheets, fonts and attachments

Nothing is fetched from the network when a mail is built. Every file a template names is a
`massmail:Asset` of the mailing or of its letterhead, found by its `name`:

| In the template | Asset |
|---|---|
| `<img src="logo.png">` or `![Logo](logo.png)` | `name: "logo.png"`, `role: "asset"`; embedded in the mail (or linked, with `images: "link"`) |
| `<link rel="stylesheet" href="style.css">` | `name: "style.css"`, `role: "asset"`; the rules are written into the elements, as mail programs need it |
| a file for every mail | `role: "attachment"`; in the mail it is called by the file name of its content, else `attachment-<n>` by its place (with a warning) |
| a file for some rows | `role: "file"`; the row names it in the column given as `attachmentColumn`; in the mail it is called by the file name of its content, which it must have |

- `logo.png`, `./logo.png` and `/logo.png` name the same asset. An asset of the mailing wins over
  one of the letterhead with the same name.
- An asset counts only when its `ownerId` is the id of the mailing or letterhead **and** it is
  linked to it (`massmail:Asset.mailing` or `massmail:Asset.letterhead`).
- A reference to `http://` or `https://` is an error, unless the mailing has `images: "link"`.
- Scripts and other active content are removed from the HTML; `warnings` of `preview` and of the
  row say what was removed or looks wrong (a missing `alt` text, an HTML part above 102 KB).
- SVG images are refused: the row fails (`massmail.render_failed` at its `massmail:Row`).
- The assets of role `asset` and `attachment` of a mailing and its letterhead hold at most 8 MiB
  together (`massmail.too_many_parts`): every call that builds mails reads them all. A file of
  role `file` larger than a mail can be is not read, and the rows naming it fail.

## Recipients

| Setting of the mailing | Meaning |
|---|---|
| `toColumns`, `ccColumns`, `bccColumns` | Columns that hold addresses. A cell may hold several, separated by `,` or `;`, each bare or as `Name <address>` |
| `to`, `cc`, `bcc` | Addresses every mail goes to as well |
| `skipColumn` | A row with `nein`, `no`, `false` or `0` in this column is left out |
| `attachmentColumn` | The column that names an asset of role `file` to attach; an empty cell attaches nothing |
| `redirectTo` | Test mode: every mail goes to this one address only, its subject marked `[TEST to <original recipients>]` |

Every row needs at least one To address. A mailing needs `toColumns` or `to`.

## The list

| Format | Rules |
|---|---|
| CSV | The first line is the header. The delimiter is detected (or given as `delimiter`); UTF-8, with or without byte order mark |
| XLSX, XLS, ODS | The first row of the first sheet (or of `sheet`) is the header |
| JSON | A flat array of objects; the keys are the columns |

Empty rows are left out. The list has at most 5000 rows and 16 MiB. `acceptList` takes a list in
with one call and keeps it as an object of its own (`massmail:RecipientList`); the preparation
reads it and makes one mail per row at the module `mail`, a list of up to 25 rows within the call,
a longer one in portions of 25 rows ([preparing](operations.md#preparing)).

- An error of the list as a whole (not readable, a column missing, no row, too large) stops the
  preparation; `progress` names it in `preparing.listError`. Take a corrected list in.
- A row that cannot become a mail (a bad address, no To address, a mail that is too large) does
  not stop the list: it becomes a `massmail:Row` with its error, and the mailing is
  `checked_with_errors`. It cannot be approved like that. Leave the rows out (`skip`), or fix them
  in the list, discard the prepared mails (`discard` with `then: "draft"`) and take the corrected
  list in.

## Changes against earlier versions

The template language is the same since version 0.1.0. Since 0.2.0 line breaks inside a cell are
kept, SVG images are refused, attachments are called by the file name of their content, and
address cells may be separated by `,` as well as `;`. Since 0.4.0 a faulty row no longer stops the
list. What breaks against 0.3.0 is listed in
[operations](operations.md#breaking-changes-against-030).
