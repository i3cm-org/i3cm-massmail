import type { CarrierDef, FilterDef, HookDef, OperationDef, ProfileDef } from "@i3cm/lib";

/**
 * The massmail module: one template sent to every row of a recipient list, built in the kernel
 * (`i3cm_text::mail`), sent by the SMTP drone (for Amazon SES its SMTP endpoint), and what the
 * provider reports later (bounces, complaints) recorded by the event drone. It sends nothing
 * itself. Requires `mail` for the mailbox a mailing is sent from.
 */
export const module = { name: "massmail", requires: ["base", "mail"] };
export const rooms: string[] = ["massmail"];

// Deliveries, events and approvals are written by the module only (the carrier `system`, after
// its own checks); people and drones get read rights on them and the narrow write rights the
// operations ask for with `may`.
export const profiles: ProfileDef[] = [
  /** Reads mailings, letterheads, assets, deliveries, events and approvals below the module room. */
  { name: "reader", rights: [
    { sign: "+", art: ["read"], types: ["massmail:Mailing", "massmail:Letterhead", "massmail:Asset", "massmail:Delivery", "massmail:Event", "massmail:Approval"], room: "massmail" } ] },
  /**
   * Writes mailings, letterheads and their assets, loads recipients, previews and builds the
   * mails, cancels. Does not approve. Needs `mail:mailboxUser` (read on the mailbox) as well. The
   * state of a mailing (`status`, `createdBy`, `renderedHash`, `approvedBy`, …) stays the
   * module's (hook `checkMailing`), and an approved mailing cannot be changed.
   */
  { name: "author", includes: ["massmail:reader"], rights: [
    { sign: "+", art: ["create", "write", "delete"], types: ["massmail:Mailing", "massmail:Letterhead", "massmail:Asset"], room: "massmail" } ] },
  /**
   * Approves mailings (`approve` creates a `massmail:Approval` in the approver's identity). Only
   * accounts of persons approve (`massmail.human_required` for agents and drones). With
   * `fourEyes` on a mailing its author may not approve it, even with this profile.
   */
  { name: "approver", includes: ["massmail:reader"], rights: [
    { sign: "+", art: ["create"], types: ["massmail:Approval"], room: "massmail" } ] },
  /**
   * For the SMTP drone: reads mailings and deliveries (`sendJob`) and may write only queued
   * deliveries (filter `needsSend`), which is what `sent` asks before it records the report.
   * Needs `mail:dispatcher` (the mailbox's SMTP access) as well.
   */
  { name: "dispatcher",
    selfService: "the sending drone ends the queue entry of a delivery it sent; that it then may no longer write it is intended", rights: [
    { sign: "+", art: ["read"], types: ["massmail:Mailing", "massmail:Delivery"], room: "massmail" },
    { sign: "+", art: ["write"], types: ["massmail:Delivery"], room: "massmail", when: "@needsSend" } ] },
  /**
   * For the event drone: reads deliveries and may create events, which is what `recordEvent` asks
   * before it records one as the carrier. It is a plain create right: the drone could also create
   * events directly, so give the profile only to the drone.
   */
  { name: "eventSink", rights: [
    { sign: "+", art: ["read"], types: ["massmail:Delivery", "massmail:Event"], room: "massmail" },
    { sign: "+", art: ["create"], types: ["massmail:Event"], room: "massmail" } ] },
  /** Only for the carrier `system`: writes deliveries, events and the state of mailings after the operations' checks. */
  { name: "keeper",
    selfService: "only the carrier system holds this profile; module code writes with it after its own checks", rights: [
    { sign: "+", art: ["read", "write"], types: ["massmail:Mailing"], room: "massmail" },
    { sign: "+", art: ["read"], types: ["massmail:Letterhead", "massmail:Asset", "massmail:Approval"], room: "massmail" },
    { sign: "+", art: ["read", "create", "write"], types: ["massmail:Delivery", "massmail:Event"], room: "massmail" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "root" },
    { sign: "+", art: ["read"], types: ["base:PersonAccount"], room: "root" } ] },
];

export const carriers: CarrierDef[] = [ { name: "system", profiles: ["keeper"] } ];

/**
 * The work list of the SMTP drone. `needsSend`: queued deliveries; it serves events and is the
 * condition of the `dispatcher` write right. `readyToSend`: those whose wait after a `retry` is
 * over (it uses `now()`, so it is polled, taken by lock). `bounced` and `complained`: deliveries
 * the provider reported; the data a suppression list would start from (the module keeps none).
 */
export const filters: Record<string, FilterDef> = {
  needsSend: { type: "massmail:Delivery", where: "status = 'queued'" },
  readyToSend: { type: "massmail:Delivery", where: "@needsSend and (retryAfter.empty() or retryAfter <= now())" },
  renderFailed: { type: "massmail:Delivery", where: "status = 'renderFailed'" },
  bounced: { type: "massmail:Delivery", where: "outcome = 'bounced'" },
  complained: { type: "massmail:Delivery", where: "outcome = 'complained'" },
};

/**
 * Code in `ops/` (WebAssembly component), in the caller's identity; the steps marked (system)
 * write as carrier `system` after their checks:
 * - `createMailing {name, mailbox, subject, body, letterhead?, room?, …}`: a mailing in `draft`;
 *   checks the template, the letterhead and the sender address first; returns `{mailing, fields}`
 *   (the columns the template uses);
 * - `loadRecipients {id, upload, filename?, mediaType?, format?, delimiter?, sheet?}`: reads the
 *   list (CSV, XLSX, ODS, JSON; at most 2000 rows), checks columns and addresses of every row,
 *   stores the list as the mailing's content and one `pending` delivery per row (system);
 * - `preview {id, line? | row?}`: the mail of one row (`subject`, `html`, `text`, `eml`, `rcpt`,
 *   `warnings`, `bytes`); stores nothing;
 * - `renderBatch {id, limit?}`: builds up to `limit` (50, at most 150) pending deliveries (system);
 *   call until `left` is 0; starts over when the mailing changed since the last batch;
 * - `progress {id}`: deliveries by status;
 * - `approve {id, count}`: only when all rows are built, none failed, nothing changed and `count`
 *   is their number; creates the approval (caller) and queues up to 500 deliveries per call
 *   (system); call again until `left` is 0;
 * - `cancel {id}`: the mailing and its unsent deliveries become `cancelled` (system), 500 per call;
 * - `sendJob {id}`: `{eml, rcpt, mailbox, messageId}` of a queued delivery for the SMTP drone;
 * - `sent {id, status, at?, error?, smtpResponse?}`: the drone's report (`sent`/`done`, `failed`,
 *   `retry`), only for a caller who may write the queued delivery (`dispatcher`) (system);
 * - `recordEvent {delivery, kind, eventKey, at?, subType?, recipients?, diagnostic?, messageId?}`:
 *   one provider event, once per `eventKey`, and the delivery's `outcome` (system);
 * - `checkMailing` (hook only): for everyone but the carrier, a new mailing is a `draft` created
 *   by the caller; `status`, `createdBy`, `renderedHash`, `approvedBy`, `approvedAt`,
 *   `dispatcher`, `columns`, `rows`, `skipped` and `listSha256` are written by the module only;
 *   `fourEyes` cannot be switched off; an approved or cancelled mailing, its mailbox and its
 *   letterhead cannot change (`massmail.mailing_fixed`).
 *
 * `approve` is for persons only (`base:PersonAccount`, else `massmail.human_required`) who may
 * create a `massmail:Approval` (profile `approver`); it queues only with an approval of the
 * mailing's current fingerprint (`massmail.not_approved`).
 */
export const operations: OperationDef[] = [
  { name: "createMailing" },
  { name: "loadRecipients", impersonates: ["system"] },
  { name: "preview" },
  { name: "renderBatch", impersonates: ["system"] },
  { name: "progress", impersonates: ["system"] },
  { name: "approve", impersonates: ["system"] },
  { name: "cancel", impersonates: ["system"] },
  { name: "sendJob" },
  { name: "sent", impersonates: ["system"] },
  { name: "recordEvent", impersonates: ["system"] },
  { name: "checkMailing", impersonates: ["system"], hookOnly: true },
];

/** The state of a mailing is the module's; an approved mailing is fixed (see `checkMailing`). */
export const hooks: HookDef[] = [
  { type: "massmail:Mailing", on: "create", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "update", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "mailbox", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "mailbox", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "letterhead", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "letterhead", phase: "before", op: "checkMailing" },
];
