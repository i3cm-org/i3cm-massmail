import type { CarrierDef, FilterDef, HookDef, OperationDef, ProfileDef } from "@i3cm/lib";

/**
 * The massmail module: one template sent to every row of a recipient list. The module keeps the
 * mailing, the list, the check of every mail before the approval and the approval by a person;
 * the mails are built with the kernel's mail merge (`i3cm_text::merge`) and are to be handed to
 * the module `mail` (`mail:sendRendered`), which queues, sends and keeps them. It sends nothing
 * itself. Requires `mail` for the mailbox a mailing is sent from.
 */
export const module = { name: "massmail", requires: ["base", "mail"], version: "0.2.0" };
export const rooms: string[] = ["massmail"];

/**
 * A profile with the kind of holder it is meant for (`assign`): `person` (given to persons in the
 * user administration), `account` (drones, workers, carriers) or `data` (assigned by module code).
 */
type Profile = ProfileDef & { assign: "person" | "account" | "data" };

// Rows and approvals are written by the module only (the carrier `system`, after its own checks);
// people get read rights on them. No right carries a condition.
export const profiles: Profile[] = [
  /** Reads mailings, letterheads, assets, rows and approvals below the module room. */
  { name: "reader", assign: "person", rights: [
    { sign: "+", art: ["read"], types: ["massmail:Mailing", "massmail:Letterhead", "massmail:Asset", "massmail:Delivery", "massmail:Approval"], room: "massmail" } ] },
  /**
   * Writes mailings, letterheads and their assets, loads recipients, previews and checks the
   * mails, cancels. Does not approve. Needs `mail:mailboxUser` (read on the mailbox) as well. The
   * state of a mailing (`status`, `createdBy`, `renderedHash`, `approvedBy`, …) stays the
   * module's (hook `checkMailing`), and an approved mailing cannot be changed.
   */
  { name: "author", assign: "person", includes: ["massmail:reader"], rights: [
    { sign: "+", art: ["create", "write", "delete"], types: ["massmail:Mailing", "massmail:Letterhead", "massmail:Asset"], room: "massmail" } ] },
  /**
   * Approves mailings (`approve` creates a `massmail:Approval` in the approver's identity). Only
   * accounts of persons approve (`massmail.human_required` for agents and drones). With
   * `fourEyes` on a mailing its author may not approve it, even with this profile.
   */
  { name: "approver", assign: "person", includes: ["massmail:reader"], rights: [
    { sign: "+", art: ["create"], types: ["massmail:Approval"], room: "massmail" } ] },
  /** Only for the carrier `system`: writes rows and the state of mailings after the operations' checks. */
  { name: "keeper", assign: "account",
    selfService: "only the carrier system holds this profile; module code writes with it after its own checks", rights: [
    { sign: "+", art: ["read", "write"], types: ["massmail:Mailing"], room: "massmail" },
    { sign: "+", art: ["read"], types: ["massmail:Letterhead", "massmail:Asset", "massmail:Approval"], room: "massmail" },
    { sign: "+", art: ["read", "create", "write"], types: ["massmail:Delivery"], room: "massmail" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "root" },
    { sign: "+", art: ["read"], types: ["base:PersonAccount"], room: "root" } ] },
];

export const carriers: CarrierDef[] = [ { name: "system", profiles: ["keeper"] } ];

/**
 * `renderFailed`: rows whose mail could not be built; they block the approval. `handFailed`: rows
 * the module `mail` refused when they were handed over.
 */
export const filters: Record<string, FilterDef> = {
  renderFailed: { type: "massmail:Delivery", where: "status = 'renderFailed'" },
  handFailed: { type: "massmail:Delivery", where: "status = 'failed'" },
};

/**
 * Code in `ops/` (WebAssembly component), in the caller's identity; the steps marked (system)
 * write as carrier `system` after their checks:
 * - `createMailing {name, mailbox, subject, body, letterhead?, room?, …}`: a mailing in `draft`;
 *   checks the template, the letterhead and the sender address first; returns `{mailing, fields}`
 *   (the columns the template uses). `onBehalfOf` is refused; `maxMailSizeKb` is 1 to 2048;
 * - `loadRecipients {id, upload?, filename?, mediaType?, format?, delimiter?, sheet?}`: loads the
 *   list in portions of at most 40 rows per call; call until `left` is 0. The first call (with
 *   `upload`) reads the whole list (CSV, XLSX, ODS, JSON; at most 2000 rows), checks columns and
 *   addresses of every row, stores it as the mailing's content and keeps its reading options and
 *   column settings (`listOptions`); every call creates the next `pending` rows (system), numbered
 *   by `seq`: rows naming no file first, then by the file they name, then by line;
 * - `preview {id, line? | row?}`: the mail of one row as it would be handed to `mail`
 *   (`subject`, `html`, `text`, `images`, `to`, `cc`, `bcc`, `attachments`, `size`, `warnings`);
 *   stores nothing;
 * - `renderBatch {id, limit?}`: checks the next rows after `checkedSeq`, up to `limit` (25, also
 *   the most), and records the result at each, no message (system); call until `left` is 0;
 *   after a change of the mailing a call first only sets up to 50 checked rows back to `pending`
 *   (`restarted`, `left` the rows still to check);
 * - `progress {id}`: rows by status, `loaded` and `checked`;
 * - `approve {id, count}`: only when all rows are checked, none failed, nothing changed and
 *   `count` is their number; creates the approval (caller) and sets the mailing to `approved`
 *   (system); queues nothing;
 * - `cancel {id}`: sets the mailing to `cancelled` (system); rows are not written;
 * - `checkMailing` (hook only): for everyone but the carrier, a new mailing is a `draft` created
 *   by the caller; `status`, `createdBy`, `renderedHash`, `checkedSeq`, `approvedBy`, `approvedAt`,
 *   `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`, `loaded`, `listOptions`,
 *   `handedSeq`, `handedAt` and `generator` are written by the module only; `fourEyes` cannot be
 *   switched off; an approved or cancelled mailing, its mailbox and its letterhead cannot change
 *   (`massmail.mailing_fixed`); while the list is being loaded the address columns, `skipColumn`
 *   and `attachmentColumn` cannot change (`massmail.loading`);
 * - `checkRow` (hook only): rows are created, changed and deleted by the module only, in every
 *   state of the mailing (`massmail.module_only`); rows deleted with their mailing run no hook.
 *
 * `approve` is for persons only (`base:PersonAccount`, else `massmail.human_required`) who may
 * create a `massmail:Approval` (profile `approver`).
 */
export const operations: OperationDef[] = [
  { name: "createMailing" },
  { name: "loadRecipients", impersonates: ["system"] },
  { name: "preview" },
  { name: "renderBatch", impersonates: ["system"] },
  { name: "progress", impersonates: ["system"] },
  { name: "approve", impersonates: ["system"] },
  { name: "cancel", impersonates: ["system"] },
  { name: "checkMailing", impersonates: ["system"], hookOnly: true },
  { name: "checkRow", impersonates: ["system"], hookOnly: true },
];

/**
 * The state of a mailing is the module's; an approved mailing is fixed (see `checkMailing`). Rows
 * are the module's (see `checkRow`); attaching and detaching the type run the same hooks.
 */
export const hooks: HookDef[] = [
  { type: "massmail:Mailing", on: "create", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "update", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "mailbox", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "mailbox", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "letterhead", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "letterhead", phase: "before", op: "checkMailing" },
  { type: "massmail:Delivery", on: "create", phase: "before", op: "checkRow" },
  { type: "massmail:Delivery", on: "update", phase: "before", op: "checkRow" },
  { type: "massmail:Delivery", on: "delete", phase: "before", op: "checkRow" },
];
