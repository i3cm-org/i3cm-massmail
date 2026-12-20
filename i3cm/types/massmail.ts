import { ns, hasContent, partOf, indexed, requires, Ref, DateTime, Enum, Int } from "@i3cm/lib";
import { Mailbox } from "@i3cm/mail";

/**
 * A letterhead: the frame every mail of a mailing is put into. `html` is a full HTML document
 * with `{{ content }}` where the mail's body goes; `txt` the same for the text part (else the
 * text part is derived from the HTML). Images, stylesheets and fonts the letterhead uses are its
 * assets (`massmail:Asset` with `ownerId` set to the letterhead and linked to it).
 */
@ns("massmail")
export class Letterhead {
  @indexed name!: string;
  html!: string;
  txt?: string;
  description?: string;
}

/**
 * A file a mailing or letterhead uses, as content: `role` `asset` (an image, stylesheet or font
 * the template names by `name`, default), `attachment` (attached to every mail) or `file`
 * (attached to the mails whose row names it in the `attachmentColumn`). `ownerId` is the id of the
 * mailing or letterhead, and the asset is linked to it (`mailing` or `letterhead`); only assets
 * with both count.
 */
@ns("massmail")
@hasContent()
export class Asset {
  @indexed ownerId!: string;
  @indexed name!: string;
  role?: Enum<"asset" | "attachment" | "file">;
  @partOf mailing?: Ref<Mailing, "assets">;
  @partOf letterhead?: Ref<Letterhead, "assets">;
}

/**
 * A mailing: one template sent to every row of a recipient list. The template is `subject` and
 * `body` (Markdown, HTML or text, `format`), with MiniJinja placeholders `{{ column }}` filled
 * from the row and escaped for the format; `letterhead` frames it. The content is the recipient
 * list as taken in (`loadRecipients`); `columns`, `rows`, `skipped` and `listSha256` describe it.
 *
 * Sender: the address the module `mail` sends from for `mailbox` (the first that is set of
 * `sendFrom`, `smtpAccount` and `account`) with `fromName`; `mail` writes the sender headers
 * itself. Recipients: the address columns `toColumns`, `ccColumns`, `bccColumns` of the row and
 * the fixed lists `to`, `cc`, `bcc`. `skipColumn`: a row with `nein`, `no`, `false` or `0` there
 * is left out. `attachmentColumn`: the name of an asset (role `file`) to attach. With
 * `redirectTo` every mail goes to that one address instead, its subject marked `[TEST to …]`.
 * `sesConfigurationSet` adds the header `X-SES-MESSAGE-TAGS` to every mail, with the tags
 * `massmail-mailing` and `massmail-delivery`, which name the mailing and the row of a mail, and
 * the header `X-SES-CONFIGURATION-SET` with its value to each package handed to `mail`.
 * `maxMailSizeKb` (1 to 2048, default 2048) limits one mail as the module `mail` counts it.
 *
 * `status`: `draft` (template and list may still change; mails are checked), `approved`
 * (`approvedBy`, `approvedAt`) or `cancelled`; `rendering` is no longer written and counts as a
 * draft (drafts of 0.2.0 may carry it; every write of the module there sets `draft`).
 * `checkedSeq`: every row up to this `seq` is checked, every row after it is `pending`.
 * `renderedHash` is the fingerprint of everything the checked mails came from; a change of
 * template, letterhead, assets, list, mailbox or its sender address makes `approve` refuse;
 * `prepare` asks for a new check, which starts over. With `fourEyes` the author may not approve; once on, it stays on.
 * The rows are created in portions: `loaded` counts the rows created so far (complete when it is
 * `rows`), `listOptions` keeps, as JSON, the reading options the list was taken in with
 * (`format`, `delimiter`, `sheet`, `filename`, `mediaType`) and, once it is read, the column
 * settings (`toColumns`, `ccColumns`, `bccColumns`, `skipColumn`, `attachmentColumn`); while the
 * list is being loaded these columns cannot change. When it is
 * approved, `dispatcher` is the account of the person who approved it, the only one that hands
 * it over (`sendBatch`; `mail` checks it as well), and `sender` the sender address of the mailbox
 * at that time; `handedSeq` says how far the rows are handed over (every row up to this `seq` is
 * handed over or failed) and `handedAt` when; `status` stays `approved` while and after the rows
 * are handed over, and all are when `handedSeq` is `rows`. `generator` is the id of the generator
 * (a time order of the kernel in the approver's identity) that calls `sendBatch` once a minute;
 * set by `approve` unless `autoSend` is false, cleared when the generator is removed with the last
 * row or after a cancelled mailing has nothing left at `mail`; while it is set, the mailing is not
 * deleted. The state attributes (`status`, `createdBy`, `renderedHash`, `checkedSeq`,
 * `approvedBy`, `approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`,
 * `loaded`, `listOptions`, `handedSeq`, `handedAt`, `generator`, `checkFailed`, `failedRows`,
 * `failedAckAt`, `handRestingSince`, `taskDue`) are written by the module only; otherwise an
 * approved or cancelled mailing does not change.
 *
 * `checkFailed` counts the rows checked up to `checkedSeq` whose mail cannot be built
 * (`renderFailed`); `failedRows` the rows that failed when they were handed over (refused by
 * `mail` or given up); `failedAckAt` when someone accepted them (`acknowledge`), which ends the
 * task about them. `handRestingSince` is the time since which the hourly check `watch` found the
 * mailing's generator resting; while it is set the `dispatcher` has a task; `watch` clears it when
 * the generator runs again or is gone, and so does a `sendBatch` that moves the pointer. An empty
 * `renderedHash` at a draft whose rows are loaded means: not checked, or changed since the check
 * (the hook `noteChange` empties it). `taskDue` names the task a mailing waits for when the module
 * is built to leave attaching to `watch` (one of the states of its task); the module as delivered
 * attaches the task in the operation itself and never writes it. While the part
 * `massmail:Preparing` hangs, the list is being prepared (`rows`, `columns` and `skipped` are
 * missing until the list is read); `loadRecipients` attaches it to every list that is not loaded
 * and checked within the call.
 */
@ns("massmail")
@hasContent()
export class Mailing {
  @indexed name!: string;
  subject!: string;
  body!: string;
  format?: Enum<"md" | "html" | "txt">;
  text?: string;
  preheader?: string;
  placeholders?: boolean;
  images?: Enum<"embed" | "link">;
  parts?: Enum<"html" | "text">;
  textWidth?: Int;
  fromName?: string;
  replyTo?: string[];
  to?: string[];
  cc?: string[];
  bcc?: string[];
  toColumns?: string[];
  ccColumns?: string[];
  bccColumns?: string[];
  skipColumn?: string;
  attachmentColumn?: string;
  sesConfigurationSet?: string;
  redirectTo?: string;
  maxMailSizeKb?: Int;
  fourEyes?: boolean;
  @indexed status!: Enum<"draft" | "rendering" | "approved" | "cancelled">;
  createdBy?: string;
  columns?: string[];
  rows?: Int;
  skipped?: Int;
  listSha256?: string;
  renderedHash?: string;
  checkedSeq?: Int;
  approvedBy?: string;
  approvedAt?: DateTime;
  dispatcher?: string;
  sender?: string;
  loaded?: Int;
  listOptions?: string;
  handedSeq?: Int;
  handedAt?: DateTime;
  generator?: string;
  checkFailed?: Int;
  failedRows?: Int;
  failedAckAt?: DateTime;
  handRestingSince?: DateTime;
  @indexed taskDue?: Enum<"prepare_failed" | "prepare_stalled" | "check_needed" | "rows_failed" | "approve" | "handover_stopped" | "rows_not_handed">;
  mailbox!: Ref<Mailbox, "massmailMailings">;
  letterhead?: Ref<Letterhead, "mailings">;
}

/**
 * The preparation of a mailing's list, a part attached to the mailing while its list is read,
 * loaded or checked in portions (`stepPrepare`, by the operations drone or by hand), or while it is
 * in its error state; the module attaches and detaches it (`prepare`; hook `checkPreparing`), and
 * the portion that checks the last row detaches it. Its attributes start with `prepare` because the
 * filters of the type name them alone and none may share the name of an attribute of the mailing.
 * The phase of the work (`list`, `load`, `check`) follows from `rows`, `loaded` and `checkedSeq`
 * of the mailing.
 * - `prepareSince`: since when the preparation is open; set anew with every portion that works.
 * - `prepareTries`: tries reported as failed in a row (`failPrepare`); a portion that works
 *   empties it. `prepareRetryAfter`: the earliest next try after a `retry`.
 * - `prepareError`: the last error as `<error_id>: <description>`, at most 2000 characters; it
 *   names line numbers and column names, never a value of the list.
 * - `prepareStatus`: empty while it is worked through, `failed` in the error state (a final error
 *   of the list, `failPrepare` with `failed`, or the third try).
 */
@ns("massmail")
@requires(Mailing)
export class Preparing {
  @indexed prepareSince!: DateTime;
  @indexed prepareTries?: Int;
  @indexed prepareRetryAfter?: DateTime;
  prepareError?: string;
  @indexed prepareStatus?: Enum<"failed">;
}

/**
 * One row of a mailing's list and the result of checking its mail. `values` is the row (JSON
 * object of column to value), `line` its line in the list, `seq` its number in the order rows
 * are checked and handed over (1 to the number of rows, without gaps; rows naming no file first,
 * then by the file they name, then by line). The row holds no message: the mail is built by the
 * module `mail` when the row is handed over. Rows are fixed once loaded: only the module creates,
 * changes or deletes them (hook `checkRow`); deleting the mailing deletes them.
 *
 * `status`: `pending` → `rendered` (checked: `subject`, `bytes` as `mail` counts them,
 * `warnings`, `file` the normalized name of the file the row attaches, `partsHash` the fingerprint
 * of everything its mail is made of) or `renderFailed` (`renderError`). A row handed over stays
 * `rendered` (its mail is the `mail:Mail` with `campaign` the mailing's id and `campaignKey` the
 * row's id); `failed` is a row `mail` refused when it was handed over (`error`).
 */
@ns("massmail")
export class Delivery {
  @indexed mailingId!: string;
  line!: Int;
  @indexed seq!: Int;
  values!: string;
  @indexed status!: Enum<"pending" | "rendered" | "renderFailed" | "failed">;
  renderError?: string;
  warnings?: string;
  subject?: string;
  bytes?: Int;
  @indexed file?: string;
  partsHash?: string;
  error?: string;
  @partOf mailing!: Ref<Mailing, "deliveries">;
}

/**
 * The confirmation that a mailing may be sent: by whom (the creator), when (`at`), how many mails
 * (`count`) and the fingerprint they were checked with (`fingerprint`). `rowHashes` binds it to the
 * rows: the rows in the order of `seq` form blocks of 20, and `rowHashes[j]` is the SHA-256 (hex)
 * of the canonical JSON of `[seq, id, partsHash]` of each row of block j+1; `sendBatch` compares
 * the blocks it hands over with them. Created by `approve` in the approver's identity, so the
 * right to create it is the right to approve; it stands only together with the state `approve`
 * writes at the mailing, and nobody but the module changes or deletes it (hook `checkApproval`).
 * `mailing` is a plain reference, not a part: the rights on an approval come from its room only,
 * and it stays as a record when its mailing is deleted (`mailingId`).
 */
@ns("massmail")
export class Approval {
  @indexed mailingId!: string;
  count!: Int;
  fingerprint?: string;
  at!: DateTime;
  rowHashes!: string[];
  mailing?: Ref<Mailing, "approvals">;
}
