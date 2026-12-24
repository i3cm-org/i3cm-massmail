# Example: a club invitation

A small mailing to try the module with: an invitation of a made-up club to its annual meeting.
All names and addresses are invented (`example.org`). The texts are German, because the sample
shows a mailing as a German club would write it; the column names are German too.

| File | What it is |
|---|---|
| [`message.md`](message.md) | The body of the mailing in Markdown, with the placeholders `{{ vorname }}`, `{{ nachname }}`, `{{ datum }}` and a part only for rows with a `funktion` |
| [`recipients.csv`](recipients.csv) | The recipient list: `;` as delimiter, the header in line 1, two recipients |
| [`letterhead/layout.html`](letterhead/layout.html) | The letterhead for the HTML part; `{{ content }}` is where the body goes |
| [`letterhead/layout.txt`](letterhead/layout.txt) | The letterhead for the text part |
| [`letterhead/logo.png`](letterhead/logo.png), [`letterhead/style.css`](letterhead/style.css) | The assets the letterhead names |

## Columns of the list

| Column | Used as |
|---|---|
| `to` | To addresses (`toColumns: ["to"]`) |
| `cc` | Cc addresses (`ccColumns: ["cc"]`); the second row has two, separated by `;`, the first none |
| `vorname`, `nachname`, `datum` | Placeholders of the body |
| `funktion` | Placeholder inside `{% if funktion %}`: only the first row gets that paragraph |

The values `*Stern*` and `<b>Meier</b>` are in the list on purpose: they show that a value cannot
bring Markdown or HTML of its own. Both appear in the mail exactly as typed.

## Use it

[docs/developer/walkthrough.md](../../docs/developer/walkthrough.md) takes this folder through
every call: the letterhead with its two assets, `createMailing`, `acceptList` (which takes the
list in and prepares the two rows within the call: one finished mail per row at the `mail`
module), `preview`, `progress`, the approval by a person with the number of mails (`approve` with
`count: 2`), the hand-over by the operations drone (`stepHandOver`), and `confirmClose` once the
mailing is closed. A subject for it:
`Einladung zum Jahrestreffen, {{ vorname }}`.

How templates, letterheads and lists are written is in
[docs/developer/templates.md](../../docs/developer/templates.md).

The hand-over gives the prepared mails their order to send, and the `mail` module sends real
mails. To try it without reaching `example.org`, create the mailing with `redirectTo` set to an
address of your own.
