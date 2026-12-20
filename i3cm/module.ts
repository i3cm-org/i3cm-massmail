import type {
  CarrierDef, FilterDef, HookDef, OperationDef, ProfileDef, ScheduleDef,
} from "@i3cm/lib";

/**
 * The massmail module: one template sent to every row of a recipient list. The module keeps the
 * mailing, the list, the check of every mail before the approval and the approval by a person;
 * the mails are built with the kernel's mail merge (`i3cm_text::merge`) and handed over to the
 * module `mail` (`mail:sendRendered`) by the person who approved, which queues, sends and keeps
 * them. It sends nothing itself. Requires `mail` (0.13.6 or later) for the mailbox a mailing is
 * sent from, `sendRendered` and `cancelCampaign`, and `tasks` (0.7.0-alpha.11 or later) for the
 * task the module attaches to a mailing while a person has to act on it (`tasks:Task` with the
 * role `massmail:approver`). Kernel 0.12.8 or later.
 */
export const module = { name: "massmail", requires: ["base", "mail", "tasks"], version: "0.3.0", minKernel: "0.12.8" };
export const rooms: string[] = ["massmail"];

/**
 * A profile with the kind of holder it is meant for (`assign`): `person` (given to persons in the
 * user administration), `account` (drones, workers, carriers) or `data` (assigned by module code).
 */
type Profile = ProfileDef & { assign: "person" | "account" | "data" };

// Rows and approvals are written by the module only (the carrier `system`, after its own checks);
// people get read rights on them. No right carries a condition.
export const profiles: Profile[] = [
  /**
   * Reads mailings, letterheads, assets, rows, approvals, the preparation and the tasks of
   * mailings below the module room.
   */
  { name: "reader", assign: "person", rights: [
    { sign: "+", art: ["read"], types: ["massmail:Mailing", "massmail:Letterhead", "massmail:Asset", "massmail:Delivery", "massmail:Approval", "massmail:Preparing", "tasks:Task"], room: "massmail" } ] },
  /**
   * Writes mailings, letterheads and their assets, loads recipients, previews and checks the
   * mails, cancels. Does not approve. The responsible role of the tasks of checking a mailing
   * (`check_needed`, `rows_failed`). Needs `mail:mailboxUser` (read on the mailbox) as well. The
   * state of a mailing (`status`, `createdBy`, `renderedHash`, `approvedBy`, …) stays the
   * module's (hook `checkMailing`), and an approved mailing cannot be changed. Works on the task of
   * a mailing (status, notes), which the module attaches and detaches. Deletes a draft while
   * its list is being prepared: the kernel asks for `delete` at every type of the object, so the
   * profile holds it at `massmail:Preparing`; the hook `checkPreparing` still refuses to detach
   * the part alone.
   */
  { name: "author", assign: "person", includes: ["massmail:reader"], rights: [
    { sign: "+", art: ["create", "write", "delete"], types: ["massmail:Mailing", "massmail:Letterhead", "massmail:Asset"], room: "massmail" },
    { sign: "+", art: ["delete"], types: ["massmail:Preparing"], room: "massmail" },
    { sign: "+", art: ["write"], types: ["tasks:Task"], room: "massmail" } ] },
  /**
   * Approves mailings (`approve` creates a `massmail:Approval` in the approver's identity). Only
   * accounts of persons approve (`massmail.human_required` for agents and drones). With
   * `fourEyes` on a mailing its author may not approve it, even with this profile. The person
   * who approves also hands the mails over (`sendBatch`, by a generator in their identity or by
   * hand) and may cancel the mailings they approved; they need, at `mail`, read on the mailbox
   * and the right to create mails at it (`mail:importer` or `mail:clerk`, assigned with or
   * without a room). The responsible role of the tasks of approving and handing over; works on
   * them (status, notes), which the module attaches and detaches.
   */
  { name: "approver", assign: "person", includes: ["massmail:reader"], rights: [
    { sign: "+", art: ["create"], types: ["massmail:Approval"], room: "massmail" },
    { sign: "+", art: ["write"], types: ["tasks:Task"], room: "massmail" } ] },
  /**
   * For the account of the operations drone (`i3cm-drones`, drone line `massmail-prepare`): read
   * and write on the part of the preparation and nothing else. It sees the mailings being prepared
   * (`@massmail:readyToPrepare`) and locks them; `checkPreparing` refuses its writes, and
   * `stepPrepare` and `failPrepare` write as the carrier. It cannot read a mailing or its rows.
   */
  { name: "preparer", assign: "account", rights: [
    { sign: "+", art: ["read", "write"], types: ["massmail:Preparing"], room: "massmail" } ] },
  /**
   * Only for the carrier `system`: writes rows and the state of mailings after the operations'
   * checks, attaches and detaches the task of a mailing and links its assignees. Reads in the room
   * `root`: `mail:Mailbox` (the kernel shows a mailing's reference to its mailbox only to a reader
   * of the mailbox, so the module tells a mailbox the caller may not read from a missing one),
   * `base:PersonAccount` (a person, or an agent or drone, before an approval) and `base:Carrier`
   * (the end `assignees` of a task refers to it; the kernel links only an account the linker can
   * read).
   */
  { name: "keeper", assign: "account",
    selfService: "only the carrier system holds this profile; module code writes with it after its own checks", rights: [
    { sign: "+", art: ["read", "write"], types: ["massmail:Mailing"], room: "massmail" },
    { sign: "+", art: ["read"], types: ["massmail:Letterhead", "massmail:Asset", "massmail:Approval"], room: "massmail" },
    { sign: "+", art: ["read", "create", "write"], types: ["massmail:Delivery"], room: "massmail" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "root" },
    { sign: "+", art: ["read"], types: ["base:PersonAccount"], room: "root" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["tasks:Task"], room: "massmail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["massmail:Preparing"], room: "massmail" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
];

export const carriers: CarrierDef[] = [ { name: "system", profiles: ["keeper"] } ];

/**
 * `renderFailed`: rows whose mail could not be built; they block the approval. `handFailed`: rows
 * the module `mail` refused when they were handed over. `ownTasks`: tasks with a role of this
 * module, the tasks it attaches to mailings. `handingOver`: approved mailings with a generator.
 * `taskDue`: mailings whose task is due to be attached by `watch` (written only while operations
 * do not attach tasks themselves). `needsPrepare`: preparations the operations drone still tries
 * (it is woken by them), `readyToPrepare` those not waiting for a retry (it locks from them),
 * `preparing` every one. `handingOver`, `ownTasks`, `taskDue` and `preparing` are the lists
 * `watch` works through.
 */
export const filters: Record<string, FilterDef> = {
  renderFailed: { type: "massmail:Delivery", where: "status = 'renderFailed'" },
  handFailed: { type: "massmail:Delivery", where: "status = 'failed'" },
  ownTasks: { type: "tasks:Task", where: "role = 'massmail:approver' or role = 'massmail:author'" },
  handingOver: { type: "massmail:Mailing", where: "status = 'approved' and generator.exists()" },
  taskDue: { type: "massmail:Mailing", where: "taskDue.exists()" },
  needsPrepare: { type: "massmail:Preparing", where: "prepareStatus.empty() and (prepareTries.empty() or prepareTries < 3)" },
  readyToPrepare: { type: "massmail:Preparing", where: "@needsPrepare and (prepareRetryAfter.empty() or prepareRetryAfter <= now())" },
  preparing: { type: "massmail:Preparing", where: "prepareSince.exists()" },
};

/**
 * Code in `ops/` (WebAssembly component), in the caller's identity; the steps marked (system)
 * write as carrier `system` after their checks:
 * - `createMailing {name, mailbox, subject, body, letterhead?, room?, …}`: a mailing in `draft`;
 *   checks the template, the letterhead and the sender address first; returns `{mailing, fields}`
 *   (the columns the template uses). `onBehalfOf` is refused; `maxMailSizeKb` is 1 to 2048;
 * - `loadRecipients {id, upload, filename?, mediaType?, format?, delimiter?, sheet?}`: takes a
 *   list in with one call; refuses only what the caller can mend: no `upload`
 *   (`massmail.bad_params`), no right, no draft, rows created already (`massmail.already_loaded`).
 *   Stores the list as the mailing's content (caller) and keeps the SHA-256 the kernel names
 *   (`listSha256`) and the reading options (`listOptions`) (system). A list of at most 25 rows and
 *   256 KiB is read, loaded and checked within the call (system); any other list gets the part
 *   `massmail:Preparing` (system), and a final error of a small list is recorded in its error
 *   state. An error of the list is no refusal. Rows are numbered by `seq`: rows naming no file
 *   first, then by the file they name, then by line. Answers `{mailing, prepare, task?}`;
 * - `preview {id, line? | row?}`: the mail of one row as it would be handed to `mail`
 *   (`subject`, `html`, `text`, `images`, `to`, `cc`, `bcc`, `attachments`, `size`, `warnings`);
 *   stores nothing;
 * - `renderBatch`: gone; answers `massmail.unknown_operation` with a hint naming `prepare` and
 *   `stepPrepare`;
 * - `prepare {id}`: by a writer of a draft with a list (`listSha256`, else `massmail.no_rows`):
 *   asks for its preparation, or takes it up again after its error state; up to 25 loaded rows are
 *   checked within the call, else the part `massmail:Preparing` is attached (system); answers
 *   `{mailing, prepare}`;
 * - `stepPrepare {id}`: the next portion of the preparation, by the operations drone of
 *   `i3cm-drones` (profile `preparer`) or by a writer of the mailing; reads the list, loads 40 rows
 *   or checks up to 25 per call (system), writes a final error of the list at the part itself
 *   (`prepareStatus: failed`, `prepareError` with line numbers and column names only) and detaches
 *   the part with the last row; checks `massmail.not_a_mailing` and `massmail.not_preparing` (no
 *   part, or its error state) before the right; answers `{mailing, more, prepare}`, `more` true
 *   while work is left; call until `more` is not true;
 * - `failPrepare {id, status, errorId, description}`: the drone reports a portion that failed
 *   (`status` `retry` or `failed`); counts the tries, waits 60 s × tries after a `retry`, and puts
 *   the part into its error state with `failed` or the third try (system);
 * - `progress {id, mails?}`: rows by status, `loaded`, `checked`, `handedSeq`, `handed`,
 *   `dispatcher`, `generator` and its `generatorState`, `checkFailed`, `failedRows`,
 *   `failedAckAt`, `handRestingSince`, the task of the module (`task`) and the preparation
 *   (`prepare`: `state` `none`, `needed`, `working`, `waiting` or `failed`, `phase`, `since`,
 *   `tries`, `retryAfter`, `error`); `rendering` shows as `draft`; with `mails: true` also the
 *   mails of the mailing at `mail` by `sendStatus`, counted in the caller's identity;
 * - `approve {id, count, autoSend?}`: only when the list is loaded, all rows are checked, none
 *   failed, nothing changed, `fromName` and `replyTo` are values `mail` takes, `count` is their
 *   number, the mailbox has a sender address and the caller may create mails at the mailbox
 *   (`mail:importer` or `mail:clerk`); with `fourEyes` the mailing names its author and neither
 *   `createdBy` nor the creator the kernel records approves; creates the approval with the
 *   fingerprints of the rows (caller) and, unless `autoSend` is false, a generator in the caller's
 *   identity that calls `sendBatch {id}` once a minute, and sets the mailing to `approved` with the
 *   caller as `dispatcher` and the generator in `generator` (system); queues nothing; detaches
 *   the task `approve` (system); a draft with an empty `renderedHash` is `massmail.changed`, one
 *   being prepared (`massmail:Preparing`) `massmail.loading`;
 * - `sendBatch {id, limit?, giveUp?, resume?}`: by the `dispatcher` only; at a cancelled
 *   mailing it only calls `mail:cancelCampaign` once and removes the generator when nothing is
 *   left; otherwise it checks the next rows (at most `limit`,
 *   20, also the most) and the fingerprint of the mailing against the approval, builds their
 *   mails again and hands them to `mail:sendRendered` in one package (caller), checks that the
 *   attachments did not change meanwhile, then moves `handedSeq` behind them and marks the rows
 *   `mail` refused `failed` and counts them in `failedRows` (system), then brings the task of the
 *   mailing in step (system); call until `more` is false; with the last row the
 *   generator is removed; `giveUp` marks the next row `failed` and moves past it without handing
 *   anything over; `resume` sets a resting generator going again;
 * - `cancel {id}`: by a writer of the mailing or its `dispatcher`; the first call sets the mailing
 *   to `cancelled` (system), writes no rows, detaches no task and does not call `mail` (`more` is
 *   true as well while a task of the module hangs); every further call calls
 *   `mail:cancelCampaign` once (caller) and answers its `cancelled` and `more`; when `more` is
 *   false it removes the generator (system); then, whatever `more` says, it detaches the part of
 *   the preparation and the task (system). `mail` before 0.15 takes that call from the
 *   `dispatcher` only, `mail` 0.15 and later from anyone who may send from the mailbox and read the
 *   mailing. The first call does not hold back mails queued at `mail`: call again at once;
 * - `acknowledge {id}`: by the `dispatcher` or a writer of the mailing; at an approved mailing
 *   whose rows are all handed over and some failed, records `failedAckAt` (system), which ends the
 *   task `rows_not_handed`; answers `{mailing, acknowledged}`, false when there was nothing to
 *   acknowledge;
 * - `watch` (the module's schedule, as the carrier `system`; anyone else gets
 *   `massmail.module_only`): every hour one run over the mailings of `@handingOver`,
 *   `@ownTasks`, `@taskDue` and `@preparing`, in sections of 10 from a start that moves by 10
 *   with every run (from the `scheduled` time the kernel adds); no section starts after 4 s and no
 *   mailing is written after 7 s. It sets `handRestingSince` of an approved mailing whose
 *   generator rests, empties it when the generator runs again or is gone, detaches the part of the
 *   preparation of a cancelled mailing, passes over a preparation with a portion within the hour
 *   (the drone's), gives `prepare_stalled` to the author of one without, and brings the task in
 *   step, at most one write per mailing, without expected versions (system); leaves out, and
 *   counts in `skipped`, a mailing it cannot read or the carrier may not write; answers
 *   `{candidates, visited, written, skipped, left}`.
 *   A write that fails discards the whole run, which passes the error on unchanged;
 * - `noteChange` (hook only, phase after): see the tasks below;
 * - `checkMailing` (hook only): for everyone but the carrier, and for values under any type key
 *   of the operation (the kernel files them under the type that defines them), a new mailing is a
 *   `draft` that names the caller in `createdBy`; a type attached to an object that is a mailing
 *   already is a change of that mailing; `fromName` and `replyTo` are values `mail` takes;
 *   `status`, `createdBy`, `renderedHash`, `checkedSeq`, `approvedBy`, `approvedAt`,
 *   `dispatcher`, `columns`, `rows`, `skipped`, `listSha256`, `sender`, `loaded`, `listOptions`,
 *   `handedSeq`, `handedAt`, `generator`, `checkFailed`, `failedRows`, `failedAckAt`,
 *   `handRestingSince` and `taskDue` are written by
 *   the module only, while values under `tasks:Task` are the task's and pass; `fourEyes` cannot be
 *   switched off; an approved or cancelled mailing, its mailbox and its letterhead cannot change
 *   (`massmail.mailing_fixed`); while the list is being loaded the address columns, `skipColumn`
 *   and `attachmentColumn` cannot change (`massmail.loading`); a mailing that names a generator
 *   is not deleted, nor its type detached (`massmail.mailing_fixed`): cancel it until `more` is
 *   false first, which removes the generator;
 * - `checkPreparing` (hook only): the part `massmail:Preparing` is attached, written and detached
 *   by the module only (`massmail.module_only`); deleting the whole mailing passes;
 * - `checkRow` (hook only): rows are created, changed, deleted and linked to their mailing by the
 *   module only, in every state of the mailing (`massmail.module_only`); rows deleted with their
 *   mailing run no hook;
 * - `checkApproval` (hook only): only the carrier changes or deletes an approval; a new approval
 *   stands only if, at the end of its order, its mailing is `approved` by the account of the order
 *   at its `at` with its `fingerprint`, and it is the mailing's only approval
 *   (`massmail.module_only`).
 *
 * `approve` is for persons only (`base:PersonAccount`, else `massmail.human_required`) who may
 * create a `massmail:Approval` (profile `approver`).
 */
export const operations: OperationDef[] = [
  { name: "createMailing" },
  { name: "loadRecipients", impersonates: ["system"] },
  { name: "preview" },
  { name: "renderBatch" },
  { name: "progress", impersonates: ["system"] },
  { name: "approve", impersonates: ["system"] },
  { name: "sendBatch", impersonates: ["system"] },
  { name: "cancel", impersonates: ["system"] },
  { name: "acknowledge", impersonates: ["system"] },
  { name: "prepare", impersonates: ["system"] },
  { name: "stepPrepare", impersonates: ["system"] },
  { name: "failPrepare", impersonates: ["system"] },
  { name: "watch", impersonates: ["system"] },
  { name: "checkMailing", impersonates: ["system"], hookOnly: true },
  { name: "noteChange", impersonates: ["system"], hookOnly: true },
  { name: "checkRow", impersonates: ["system"], hookOnly: true },
  { name: "checkApproval", impersonates: ["system"], hookOnly: true },
  { name: "checkPreparing", impersonates: ["system"], hookOnly: true },
];

/**
 * `watch` every hour, as the module's carrier `system`; the one schedule of the module. The rule
 * fits the place where tasks are attached in the code (`ATTACH_IN_ORDER`): `FREQ=HOURLY` while the
 * operations attach them, `FREQ=MINUTELY;INTERVAL=10` while only `watch` does.
 */
export const schedules: ScheduleDef[] = [ { op: "watch", rrule: "FREQ=HOURLY" } ];

/**
 * Tasks: while a person has to act on a mailing, the module attaches `tasks:Task` to it with a
 * responsible role, as the carrier, and detaches it when the cause is gone: `prepare_failed`
 * (`massmail:author`, the author assigned) for a preparation in its error state,
 * `prepare_stalled` (the same) for one without a portion for an hour (noticed by `watch`),
 * `check_needed`
 * (`massmail:author`, the author assigned) for a loaded draft not checked since its last change,
 * `rows_failed` (`massmail:author`, the author assigned) for a checked draft with failed rows,
 * `approve` (`massmail:approver`, no assignees) for a checked draft without failed rows,
 * `handover_stopped` (`massmail:approver`, the dispatcher assigned) while the generator rests
 * (noticed by `watch`, up to an hour later),
 * `rows_not_handed` (`massmail:approver`, the dispatcher assigned) when every row is handed over,
 * some failed and nobody acknowledged them. The subject is `<task> · <detail>` and names nothing
 * of the mailing's content. `noteChange` (after an update of a template or recipient attribute,
 * or a link or unlink of the mailbox or letterhead, by anyone but the carrier) empties
 * `renderedHash` of a checked draft and brings the task in step, in one write.
 *
 * The state of a mailing is the module's; an approved mailing is fixed, and one with a generator
 * is not deleted (see `checkMailing`). Rows
 * are the module's (see `checkRow`); attaching and detaching the type run the same hooks. An
 * approval is checked at the end of the order that creates it, against the state of its mailing
 * (see `checkApproval`).
 */

export const hooks: HookDef[] = [
  { type: "massmail:Mailing", on: "create", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "update", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "delete", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "mailbox", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "mailbox", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "letterhead", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "letterhead", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "update", phase: "after", op: "noteChange" },
  { type: "massmail:Mailing", on: "link", end: "mailbox", phase: "after", op: "noteChange" },
  { type: "massmail:Mailing", on: "unlink", end: "mailbox", phase: "after", op: "noteChange" },
  { type: "massmail:Mailing", on: "link", end: "letterhead", phase: "after", op: "noteChange" },
  { type: "massmail:Mailing", on: "unlink", end: "letterhead", phase: "after", op: "noteChange" },
  { type: "massmail:Delivery", on: "create", phase: "before", op: "checkRow" },
  { type: "massmail:Delivery", on: "update", phase: "before", op: "checkRow" },
  { type: "massmail:Delivery", on: "delete", phase: "before", op: "checkRow" },
  { type: "massmail:Delivery", on: "link", end: "mailing", phase: "before", op: "checkRow" },
  { type: "massmail:Delivery", on: "unlink", end: "mailing", phase: "before", op: "checkRow" },
  { type: "massmail:Approval", on: "create", phase: "commit", op: "checkApproval" },
  { type: "massmail:Approval", on: "update", phase: "before", op: "checkApproval" },
  { type: "massmail:Approval", on: "delete", phase: "before", op: "checkApproval" },
  { type: "massmail:Preparing", on: "create", phase: "before", op: "checkPreparing" },
  { type: "massmail:Preparing", on: "update", phase: "before", op: "checkPreparing" },
  { type: "massmail:Preparing", on: "delete", phase: "before", op: "checkPreparing" },
];
