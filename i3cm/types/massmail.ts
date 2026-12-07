import { ns, hasContent, partOf, indexed, Ref, DateTime, Enum, Int } from "@i3cm/lib";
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
 * list as loaded (`loadRecipients`); `columns`, `rows`, `skipped` and `listSha256` describe it.
 *
 * Sender: the address of `mailbox` (`smtpAccount`, else `account`) with `fromName`; the sending
 * drone uses the mailbox's SMTP access (for Amazon SES its SMTP endpoint). Recipients: the
 * address columns `toColumns`, `ccColumns`, `bccColumns` of the row and the fixed lists `to`,
 * `cc`, `bcc` (Bcc only in the envelope). `skipColumn`: a row with `nein`, `no`, `false` or `0`
 * there is left out. `attachmentColumn`: the name of an asset (role `file`) to attach. With
 * `redirectTo` every mail goes to that one address instead, its subject marked `[TEST to …]`.
 * `sesConfigurationSet` adds the SES headers: the configuration set, and the tags
 * `massmail-mailing` and `massmail-delivery` by which the event drone finds a delivery again.
 *
 * `status`: `draft` (template and list may still change; mails are built), `rendering` (a
 * `renderBatch` left rows pending), `approved` (sending; `approvedBy`, `approvedAt`) or
 * `cancelled`. `renderedHash` is the fingerprint of everything the built mails came from; a
 * change of template, letterhead, assets, list or mailbox makes `approve` refuse and the next
 * `renderBatch` start over. With `fourEyes` the author may not approve; once on, it stays on.
 * `dispatcher` is reserved for the account that may hand the approved mails over to the module
 * `mail`; nothing sets it yet. The state attributes (`status`, `createdBy`, `renderedHash`,
 * `approvedBy`, `approvedAt`, `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`) are
 * written by the module only; an approved or cancelled mailing does not change.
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
  onBehalfOf?: string;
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
  approvedBy?: string;
  approvedAt?: DateTime;
  dispatcher?: string;
  mailbox!: Ref<Mailbox, "massmailMailings">;
  letterhead?: Ref<Letterhead, "mailings">;
}

/**
 * One mail of a mailing: one row of the list. `values` is the row (JSON object of column to
 * value), `line` its line in the list, `rcpt` the envelope recipients. The content is the built
 * message (`message/rfc822`, `renderBatch`), stable for the sending drone (same `messageId` on
 * every `sendJob`).
 *
 * `status`: `pending` → `rendered` (or `renderFailed` with `renderError`) → `queued` (`approve`)
 * → `sent` or `failed` (the drone's report, `sent`), or `cancelled`. A `retry` report keeps it
 * queued until `retryAfter`. `outcome` is what the provider reported later (`recordEvent`):
 * `delivered`, `bounced` or `complained`, the strongest wins.
 */
@ns("massmail")
@hasContent("message/rfc822")
export class Delivery {
  @indexed mailingId!: string;
  line!: Int;
  values!: string;
  rcpt!: string[];
  @indexed status!: Enum<"pending" | "rendered" | "renderFailed" | "queued" | "sent" | "failed" | "cancelled">;
  renderError?: string;
  warnings?: string;
  @indexed messageId?: string;
  subject?: string;
  bytes?: Int;
  queuedAt?: DateTime;
  retryAfter?: DateTime;
  sendAttempts?: Int;
  sendError?: string;
  smtpResponse?: string;
  sentAt?: DateTime;
  @indexed outcome?: Enum<"delivered" | "bounced" | "complained">;
  outcomeAt?: DateTime;
  @partOf mailing!: Ref<Mailing, "deliveries">;
}

/**
 * What the mail provider reported about a delivery (Amazon SES over SNS/SQS): `kind` as SES names
 * it, `subType` (bounce type, complaint feedback type), the `recipients` concerned and the
 * `diagnostic`. `eventKey` is the SNS message id; one event is recorded once.
 */
@ns("massmail")
export class Event {
  @indexed deliveryId!: string;
  kind!: Enum<"delivery" | "bounce" | "complaint" | "reject" | "deliveryDelay" | "send" | "open" | "click" | "renderingFailure">;
  @indexed eventKey!: string;
  at!: DateTime;
  subType?: string;
  recipients?: string[];
  diagnostic?: string;
  providerMessageId?: string;
  @partOf delivery!: Ref<Delivery, "events">;
}

/**
 * The confirmation that a mailing may be sent: by whom (the creator), when, how many mails and
 * the fingerprint they were built from. Created by `approve` in the approver's identity, so the
 * right to create it is the right to approve.
 */
@ns("massmail")
export class Approval {
  @indexed mailingId!: string;
  count!: Int;
  fingerprint?: string;
  at!: DateTime;
  @partOf mailing!: Ref<Mailing, "approvals">;
}
