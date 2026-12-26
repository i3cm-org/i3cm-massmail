import { ns, hasContent, partOf, indexed, requires, noFreeze, noClone, notClonable, retries, failureContext, Ref, DateTime, Enum, Int } from "@i3cm/lib";
import { Mailbox, Mail } from "@i3cm/mail";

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
 * with both count. A clone does not take `ownerId` over: the hook `onAssetCloned` sets it to the
 * mailing or letterhead the cloned asset hangs at.
 */
@ns("massmail")
@hasContent()
export class Asset {
  @indexed @noClone ownerId!: string;
  @indexed name!: string;
  role?: Enum<"asset" | "attachment" | "file">;
  @partOf mailing?: Ref<Mailing, "assets">;
  @partOf letterhead?: Ref<Letterhead, "assets">;
}

/**
 * A mailing: one template sent to every row of a recipient list. The template is `subject` and
 * `body` (Markdown, HTML or text, `format`), with MiniJinja placeholders `{{ column }}` filled
 * from the row and escaped for the format; `letterhead` frames it. `list` is the recipient list
 * (`massmail:RecipientList`), taken in with `acceptList`.
 *
 * Sender: the address the module `mail` sends from for `mailbox` (the first that is set of
 * `sendFrom`, `smtpAccount` and `account`) with `fromName`. Recipients: the address columns
 * `toColumns`, `ccColumns`, `bccColumns` of the row and the fixed lists `to`, `cc`, `bcc`.
 * `skipColumn`: a row with `nein`, `no`, `false` or `0` there is left out. `attachmentColumn`: the
 * name of an asset (role `file`) to attach. With `redirectTo` every mail goes to that one address
 * instead, its subject marked `[TEST to …]`. `sesConfigurationSet` adds the headers
 * `X-SES-CONFIGURATION-SET` and `X-SES-MESSAGE-TAGS` (tags `massmail-mailing` and
 * `massmail-delivery`) to every mail. `maxMailSizeKb` (1 to 2048, default 2048) limits one mail
 * as the module `mail` counts it. With `fourEyes` the author may not approve; once on, it stays on.
 *
 * The state is not an attribute: it follows from the subtypes attached (`Preparing`, `Prepared`,
 * `Discarding`, `Approved`, `HandOver`, `Stopping`, `Closed`). The template, the mailbox, the
 * letterhead and the list change in a draft and in a prepared mailing not yet approved (which then
 * counts as changed), not while it is prepared or discarded and never once it is approved.
 *
 * `dispatcher`: the account that stores the mails at `mail` (the module's carrier), written by the
 * module whenever a preparation starts; `mail` stores the mails of a campaign only for the account
 * the mailing names there. Written by the module only.
 *
 * `upgradeWaiting`, `upgradeWaitingAt`: why the upgrade left a mailing of an older version
 * waiting (something of it could still go out at `mail`) and when it last tried; written by the
 * module only, emptied when the mailing is brought over.
 *
 * Deprecated, kept for mailings of version 0.3.0 and earlier only (the upgrade empties them at
 * open mailings; frozen mailings keep them as records, all but `status`, which the upgrade empties
 * at every mailing; written by the module only): `status`,
 * `createdBy`, `columns`, `rows`, `skipped`, `listSha256`, `renderedHash`, `checkedSeq`,
 * `approvedBy`, `approvedAt`, `sender`, `loaded`, `listOptions`, `handedSeq`,
 * `handedAt`, `generator`, `checkFailed`, `failedRows`, `failedAckAt`, `handRestingSince`,
 * `taskDue`, and the list kept as the mailing's content.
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
  mailbox!: Ref<Mailbox, "massmailMailings">;
  letterhead?: Ref<Letterhead, "mailings">;
  @noClone list?: Ref<RecipientList, "mailings">;
  /** Deprecated (0.3.0 and earlier). */
  @indexed @noClone status?: Enum<"draft" | "rendering" | "approved" | "cancelled">;
  @noClone createdBy?: string;
  @noClone columns?: string[];
  @noClone rows?: Int;
  @noClone skipped?: Int;
  @noClone listSha256?: string;
  @noClone renderedHash?: string;
  @noClone checkedSeq?: Int;
  @noClone approvedBy?: string;
  @noClone approvedAt?: DateTime;
  @noClone dispatcher?: string;
  @noClone upgradeWaiting?: string;
  @noClone upgradeWaitingAt?: DateTime;
  @noClone sender?: string;
  @noClone loaded?: Int;
  @noClone listOptions?: string;
  @noClone handedSeq?: Int;
  @noClone handedAt?: DateTime;
  @noClone generator?: string;
  @noClone checkFailed?: Int;
  @noClone failedRows?: Int;
  @noClone failedAckAt?: DateTime;
  @noClone handRestingSince?: DateTime;
  @noClone taskDue?: string;
}

/**
 * A recipient list as taken in (`acceptList`): the file as content, `name`, the mailing it was
 * taken in for (`mailingId`) and the options it is read with (`options`, JSON: `format`,
 * `delimiter`, `sheet`, `filename`, `mediaType`). Frozen when the mailing is approved; deleted with
 * its mailing, or when another list replaces it.
 */
@ns("massmail")
@hasContent()
@notClonable
export class RecipientList {
  name!: string;
  @indexed mailingId!: string;
  options?: string;
}

/**
 * The progress of the last work on a mailing, written with every portion, outside the state of
 * the mailing: `job` (`prepare`, `discard`, `handover`), `done` of `total`, `at`.
 */
@ns("massmail")
@notClonable
export class Progress {
  @indexed mailingId!: string;
  job!: Enum<"prepare" | "discard" | "handover">;
  done!: Int;
  total?: Int;
  at!: DateTime;
}

/**
 * The preparation of a mailing: attached while its list is made into mails, portion by portion
 * (`stepPrepare`, by the operations drone). `done` rows of `total` are prepared; `errorRows` and
 * `skippedRows` count so far; `digest` is the running fingerprint of the mails made; `portion` counts
 * the portions written, `runBase` that count when the drone's current run started (a portion the
 * drone repeats is not done twice); `tx` stays empty. `listError` (`<error_id>: <description>`, without
 * anything of the list's content) holds an error of the list as a whole: the author takes another
 * list in. Failed work is counted by the kernel (`massmail:PreparingFailure`). Detached when the
 * last row is done, or by the author to stop the preparation.
 */
@ns("massmail")
@requires(Mailing)
@retries(3)
@failureContext("massmail")
@noFreeze
@noClone
export class Preparing {
  since!: DateTime;
  done?: Int;
  total?: Int;
  errorRows?: Int;
  skippedRows?: Int;
  digest?: string;
  portion?: Int;
  runBase?: Int;
  tx?: string;
  listError?: string;
  input?: string;
}

/**
 * A prepared mailing: every row of its list has a mail in the mailbox or is a `massmail:Row`.
 * `total` rows, `skippedRows` left out (by the skip column or `skip`), `errorRows` whose mail
 * could not be built; `input` is the fingerprint of the inputs the mails were made from
 * (template, mailbox, letterhead, list, assets: when it differs from the inputs now, the mailing
 * is changed), `fingerprint` that of the prepared mails and rows, which the approval names
 * (`skip` and `unskip` write it anew).
 */
@ns("massmail")
@requires(Mailing)
@noClone
export class Prepared {
  at!: DateTime;
  total!: Int;
  skippedRows?: Int;
  errorRows?: Int;
  input!: string;
  fingerprint!: string;
}

/**
 * Prepared mails being removed (`stepDiscard`): `then` what follows (`draft`, `prepare` anew,
 * `delete` the mailing), `phase` the step reached (`cancel`, `release`, `mails`, `campaign`),
 * `mailboxes` those worked (the one linked and every one a mail of the campaign names). A writer
 * of the mailing may attach it with `then` alone; the module writes the rest.
 */
@ns("massmail")
@requires(Mailing)
@retries(3)
@failureContext("massmail")
@noFreeze
@noClone
export class Discarding {
  then!: Enum<"draft" | "prepare" | "delete">;
  since?: DateTime;
  phase?: Enum<"cancel" | "release" | "mails" | "campaign">;
  portion?: Int;
  runBase?: Int;
  tx?: string;
  mailboxes?: string[];
}

/** An approved mailing: since `at`, with the approval of a person (`approval`). */
@ns("massmail")
@requires(Mailing)
@noClone
export class Approved {
  at!: DateTime;
  @noClone approval!: Ref<Approval, "approved">;
}

/**
 * The hand-over of an approved mailing's mails to `mail` (`stepHandOver`): `done` mails have the
 * order to send; `after` is the last mail of the last portion (by id).
 */
@ns("massmail")
@requires(Mailing)
@retries(3)
@failureContext("massmail")
@noFreeze
@noClone
export class HandOver {
  since!: DateTime;
  after?: string;
  done?: Int;
  portion?: Int;
  runBase?: Int;
  tx?: string;
}

/**
 * A stopped mailing: its campaign at `mail` is paused since `at`. With `final` it ends: the mails
 * not yet sent are withdrawn (`stepCancel`), the mails never handed over are deleted (`unsent`
 * counts them, `after` is the cursor; both written by the module) and the mailing is closed.
 */
@ns("massmail")
@requires(Mailing)
@retries(3)
@failureContext("massmail")
@noFreeze
@noClone
export class Stopping {
  at!: DateTime;
  final?: boolean;
  after?: string;
  unsent?: Int;
}

/**
 * A closed mailing: `reason` `sent` (all mails out) or `ended` (stopped for good), at `at`, with
 * the numbers then: `mails`, `handed`, `sent`, `failed`, `cancelled`, `skippedRows`, `errorRows`.
 * `migrated`: closed by the upgrade from an older version. `closedAt` and `closedBy` (an account
 * id): when and by whom the author confirmed the closing task (`confirmClose`); the schedule
 * freezes the mailing afterwards.
 */
@ns("massmail")
@requires(Mailing)
@noClone
export class Closed {
  at!: DateTime;
  reason!: Enum<"sent" | "ended">;
  mails?: Int;
  handed?: Int;
  sent?: Int;
  failed?: Int;
  cancelled?: Int;
  skippedRows?: Int;
  errorRows?: Int;
  migrated?: boolean;
  closedAt?: DateTime;
  closedBy?: string;
}

/**
 * The row of a list a mail of `mail` was made from: attached by the module to the mail
 * (`mail:compose` with the finished message, campaign the mailing, key the line). `mailingId`,
 * `line`, `values` (JSON: only the columns the mail uses), `partsHash` (the fingerprint of
 * everything the mail is made of), `warnings`. Only a built mail carries it; a row that becomes no
 * mail is a `massmail:Row`. Written by the module only.
 */
@ns("massmail")
@requires(Mail)
@notClonable
export class Recipient {
  @indexed mailingId!: string;
  @indexed line!: Int;
  values?: string;
  partsHash?: string;
  warnings?: string;
}

/**
 * A row of the list that became no mail, in the room of its mailing and part of it (frozen and
 * deleted with it): `mailingId`, `line`, `values` (JSON: only the columns a mail would use), and
 * `skipped` (the reason it is left out: `column` for the skip column, else as given to `skip`) or
 * `error` (`<error_id>: <description>`: the mail could not be built). Every line of a prepared
 * list is either a mail with `massmail:Recipient` or a `Row`. Written by the module only.
 */
@ns("massmail")
@notClonable
export class Row {
  @indexed mailingId!: string;
  @indexed line!: Int;
  values?: string;
  skipped?: string;
  error?: string;
  @partOf mailing?: Ref<Mailing, "rowsWithoutMail">;
}

/**
 * Deprecated: a row of a mailing of version 0.3.0 and earlier, kept with frozen mailings as a
 * record. One row of a mailing's list and the result of checking its mail. `values` is the row (JSON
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
@notClonable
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
 * (`count`) and the fingerprint of the prepared mails (`fingerprint`, as `massmail:Prepared` names
 * it); the hand-over checks it. Created by `approve` in the approver's identity, so the right to
 * create it is the right to approve; it stands only together with the `massmail:Approved` of its
 * mailing that links to it, and nobody but the module changes or deletes it (hook
 * `checkApproval`). `rowHashes` is deprecated (0.3.0 and earlier).
 * `mailing` is a plain reference, not a part: the rights on an approval come from its room only,
 * and it stays as a record when its mailing is deleted (`mailingId`).
 */
@ns("massmail")
@notClonable
export class Approval {
  @indexed mailingId!: string;
  count!: Int;
  fingerprint?: string;
  at!: DateTime;
  /** Deprecated (0.3.0 and earlier). */
  rowHashes?: string[];
  mailing?: Ref<Mailing, "approvals">;
}
