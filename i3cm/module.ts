import type {
  CarrierDef, FilterDef, HookDef, OperationDef, ProfileDef, ScheduleDef,
} from "@i3cm/lib";

/**
 * The massmail module: one template sent to every row of a recipient list. The module keeps the
 * mailing and its list, prepares one finished mail per row in the mailbox of the mailing (with
 * `mail:compose`), lets a person approve them, and hands them over to the module `mail` by
 * attaching `mail:SendOrder`; `mail` sends them. It sends nothing itself. The state of a mailing
 * follows from the subtypes attached to it (`massmail:Preparing`, `Prepared`, `Discarding`,
 * `Approved`, `HandOver`, `Stopping`, `Closed`). Requires `mail` for the mailbox, `compose`, the
 * order to send and the campaign operations, and `tasks` for the task the module attaches to a
 * mailing while a person has to act on it. Kernel 0.13.0-beta.1 or later (it protects referenced
 * objects and answers the host function `blockers`).
 */
export const module = { name: "massmail", requires: ["base", "mail", "tasks"], version: "0.5.0", minKernel: "0.13.0-beta.1",
  kernelFeatures: ["blockers"] };
export const rooms: string[] = ["massmail"];

/**
 * A profile with the kind of holder it is meant for (`assign`): `person` (given to persons in the
 * user administration), `account` (drones, workers, carriers) or `data` (assigned by module code).
 */
type Profile = ProfileDef & { assign: "person" | "account" | "data" };

export const profiles: Profile[] = [
  /**
   * Reads mailings, their lists, letterheads, assets, approvals, the subtypes of the state and
   * their failures, the progress and the tasks of mailings below the module room.
   */
  { name: "reader", assign: "person", rights: [
    { sign: "+", art: ["read"], types: ["massmail:Mailing", "massmail:RecipientList", "massmail:Letterhead", "massmail:Asset", "massmail:Approval", "massmail:Progress", "massmail:Delivery", "massmail:Recipient", "massmail:Row", "tasks:Task", "massmail:Preparing", "massmail:Prepared", "massmail:Discarding", "massmail:Approved", "massmail:HandOver", "massmail:Stopping", "massmail:Closed", "massmail:PreparingFailure", "massmail:DiscardingFailure", "massmail:HandOverFailure", "massmail:StoppingFailure"], room: "massmail" } ] },
  /**
   * Writes mailings, letterheads and their assets, takes lists in, prepares, previews, leaves rows
   * out and takes them in again (`skip`, `unskip`), and discards. Stops and resumes mailings. Does not approve. The responsible role of the tasks
   * `fix_list`, `fix_rows`, `prepare_again` and `closed`. Needs `mail:mailboxUser` (read on the
   * mailbox) as well.
   */
  { name: "author", assign: "person", includes: ["massmail:reader"], rights: [
    { sign: "+", art: ["create", "write", "delete"], types: ["massmail:Mailing", "massmail:Letterhead", "massmail:Asset", "massmail:RecipientList"], room: "massmail" },
    { sign: "+", art: ["delete"], types: ["massmail:Preparing"], room: "massmail" },
    { sign: "+", art: ["create"], types: ["massmail:Discarding"], room: "massmail" },
    { sign: "+", art: ["create", "write", "delete"], types: ["massmail:Stopping"], room: "massmail" },
    { sign: "+", art: ["write"], types: ["tasks:Task"], room: "massmail" } ] },
  /**
   * Approves mailings (`approve` creates a `massmail:Approval` in the approver's identity). Only
   * accounts of persons approve: the operation is `humanOnly` (the kernel answers
   * `operation.human_only` to agents, drones and module code), and the module checks it again
   * (`massmail.human_required`). With
   * `fourEyes` on a mailing its author may not approve it, even with this profile. Stops, resumes
   * and ends mailings. The responsible role of the task `approve`.
   */
  { name: "approver", assign: "person", includes: ["massmail:reader"], rights: [
    { sign: "+", art: ["create"], types: ["massmail:Approval"], room: "massmail" },
    { sign: "+", art: ["create", "write", "delete"], types: ["massmail:Stopping"], room: "massmail" },
    { sign: "+", art: ["write"], types: ["tasks:Task"], room: "massmail" } ] },
  /**
   * For the account of the operations drone that prepares and discards: read and write on
   * `massmail:Preparing` and `massmail:Discarding`, nothing else. It finds work by
   * `@massmail:readyToPrepare` and `@massmail:readyToDiscard` and calls `stepPrepare` and
   * `stepDiscard`, which write as the carrier.
   */
  { name: "preparer", assign: "account", rights: [
    { sign: "+", art: ["read", "write"], types: ["massmail:Preparing", "massmail:Discarding"], room: "massmail" } ] },
  /**
   * For the account of the operations drone that hands over and ends: read and write on
   * `massmail:HandOver` and `massmail:Stopping`. It finds work by `@massmail:readyToHandOver` and
   * `@massmail:readyToCancel` and calls `stepHandOver` and `stepCancel`.
   */
  { name: "handover", assign: "account", rights: [
    { sign: "+", art: ["read", "write"], types: ["massmail:HandOver", "massmail:Stopping"], room: "massmail" } ] },
  /**
   * Only for the module's carrier `system`: reads the failures of the work (so that the state
   * of a mailing shows a failed preparation to the module as well), writes the state, the links
   * of the lists, the progress, the rows without a mail (`massmail:Row`), the part
   * `massmail:Recipient` of the mails and their order to send, and the tasks of mailings, after
   * the checks of the operations. A mail is a document of `dms` and `mail:compose` creates its
   * attachments: a right on `mail:Mail` does not cover the inherited part `dms:Document`, so
   * the profile names `dms:Document` and `mail:MailAttachment` beside it: create (without it
   * `mail` refuses every new mail of the carrier), read (the module reads the mails it made
   * whole; a view leaves out the parts its reader may not read) and delete (the kernel asks for
   * delete on every type of an object, and the module deletes the mails it discards), but no
   * write: the module changes neither the document nor the attachments of a mail. Holds the
   * marker `create@mail:CampaignWrite` where the mails lie, so that `mail` lets it write the
   * unsent mails of its campaigns. Reads mailboxes, campaigns, send logs, accounts of persons
   * and carriers in the room `root`, and makes mails through `mail:compose`. Freezes mailings
   * and lists: the kernel asks `freeze` on every type an object carries itself (not on the
   * types a type requires, nor on its parts), so the profile names the types a closed mailing
   * still carries (`Prepared`, `Approved`, `Closed`) beside `Mailing` and `RecipientList`.
   */
  { name: "keeper", assign: "account",
    selfService: "only the carrier system holds this profile; module code writes with it after its own checks", rights: [
    { sign: "+", art: ["read", "write", "delete", "freeze"], types: ["massmail:Mailing", "massmail:RecipientList"], room: "massmail" },
    { sign: "+", art: ["read", "write"], types: ["massmail:Asset"], room: "massmail" },
    { sign: "+", art: ["read"], types: ["massmail:Letterhead", "massmail:Approval", "massmail:PreparingFailure", "massmail:DiscardingFailure", "massmail:HandOverFailure", "massmail:StoppingFailure"], room: "massmail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["massmail:Progress", "massmail:Delivery", "massmail:Row", "massmail:Preparing", "massmail:Prepared", "massmail:Discarding", "massmail:Approved", "massmail:HandOver", "massmail:Stopping", "massmail:Closed"], room: "massmail" },
    { sign: "+", art: ["freeze"], types: ["massmail:Prepared", "massmail:Approved", "massmail:Closed"], room: "massmail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["tasks:Task"], room: "massmail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["massmail:Recipient", "mail:Mail", "mail:SendOrder"], room: "root" },
    { sign: "+", art: ["read", "create", "delete"], types: ["dms:Document", "mail:MailAttachment"], room: "root" },
    { sign: "+", art: ["create"], types: ["mail:CampaignWrite"], room: "root" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Campaign", "mail:SendLog", "base:PersonAccount", "base:Carrier"], room: "root" } ] },
];

export const carriers: CarrierDef[] = [ { name: "system", profiles: ["keeper"] } ];

/**
 * Work for the operations drone, one filter per kind of work (the kernel leaves out objects that
 * wait for a retry or failed for good when the drone locks from them): `readyToPrepare`
 * (preparations without an error of their list), `readyToDiscard`, `readyToHandOver` and
 * `readyToCancel` (stops with `final`). `ownTasks`: tasks with a role of this module.
 * `freezable`: confirmed closed mailings that nothing keeps from freezing (no failure or open
 * work of any module on them); the schedule `watch` asks the kernel per mailing instead, which
 * also counts blocks and rights.
 */
export const filters: Record<string, FilterDef> = {
  readyToPrepare: { type: "massmail:Preparing", where: "listError.empty()" },
  readyToDiscard: { type: "massmail:Discarding", where: "then.exists()" },
  readyToHandOver: { type: "massmail:HandOver", where: "since.exists()" },
  readyToCancel: { type: "massmail:Stopping", where: "final = true" },
  freezable: { type: "massmail:Closed", where: "_freezable = true and _frozen = false and closedAt.exists()" },
  ownTasks: { type: "tasks:Task", where: "role = 'massmail:approver' or role = 'massmail:author'" },
};

/**
 * Code in `ops/` (WebAssembly component), in the caller's identity; what the module writes after
 * its checks it writes as its carrier `system`. `docs/developer/operations.md` describes each:
 * - `createMailing`, `preview`, `progress`: a draft, one mail as it would be built, the state;
 * - `acceptList` (also `loadRecipients`), `prepare`, `stepPrepare`, `failPrepare`: taking a list
 *   in and preparing its mails, portion by portion;
 * - `discard`, `stepDiscard`: removing prepared mails again;
 * - `approve`, `stepHandOver`, `failStep`: the approval of a person and the hand-over to `mail`;
 * - `stop`, `resume`, `stepCancel`: pausing, resuming and ending at `mail`;
 * - `skip`, `unskip`: a row of a prepared mailing left out, or taken in again;
 * - `confirmClose`: the author confirms the closing task of a closed mailing;
 * - `watch`, `watchUpgrade`: the schedules; `upgradeStock`: the lifecycle hook of an upgrade;
 * - the operations of the hooks below (`hookOnly`).
 * `renderBatch`, `sendBatch`, `cancel` and `acknowledge` are gone and answer
 * `massmail.unknown_operation`.
 */
export const operations: OperationDef[] = [
  { name: "createMailing" },
  { name: "acceptList", impersonates: ["system"] },
  { name: "loadRecipients", impersonates: ["system"] },
  { name: "preview" },
  { name: "progress", impersonates: ["system"] },
  { name: "prepare", impersonates: ["system"] },
  { name: "stepPrepare", impersonates: ["system"] },
  { name: "failPrepare", impersonates: ["system"] },
  { name: "discard", impersonates: ["system"] },
  { name: "stepDiscard", impersonates: ["system"] },
  { name: "failStep", impersonates: ["system"] },
  { name: "approve", impersonates: ["system"], humanOnly: true },
  { name: "stepHandOver", impersonates: ["system"] },
  { name: "stop", impersonates: ["system"] },
  { name: "resume", impersonates: ["system"] },
  { name: "stepCancel", impersonates: ["system"] },
  { name: "confirmClose", impersonates: ["system"] },
  { name: "skip", impersonates: ["system"] },
  { name: "unskip", impersonates: ["system"] },
  { name: "watch", impersonates: ["system"] },
  { name: "watchUpgrade", impersonates: ["system"] },
  { name: "upgradeStock", impersonates: ["system"], hookOnly: true },
  { name: "renderBatch" },
  { name: "sendBatch" },
  { name: "cancel" },
  { name: "acknowledge" },
  { name: "checkMailing", impersonates: ["system"], hookOnly: true },
  { name: "checkModuleOnly", impersonates: ["system"], hookOnly: true },
  { name: "checkRecipient", impersonates: ["system"], hookOnly: true },
  { name: "checkApproval", impersonates: ["system"], hookOnly: true },
  { name: "syncTask", impersonates: ["system"], hookOnly: true },
  { name: "onStopping", impersonates: ["system"], hookOnly: true },
  { name: "onDeleted", impersonates: ["system"], hookOnly: true },
  { name: "onAssetCloned", impersonates: ["system"], hookOnly: true },
  { name: "checkTask", impersonates: ["system"], hookOnly: true },
  { name: "checkDeliveries", impersonates: ["system"], hookOnly: true },
];

/**
 * `watch` every hour, as the module's carrier `system`; `watchUpgrade` every five minutes for the
 * mailings of an older version the upgrade left waiting (one per run).
 */
export const schedules: ScheduleDef[] = [
  { op: "watch", rrule: "FREQ=HOURLY" },
  { op: "watchUpgrade", rrule: "FREQ=MINUTELY;INTERVAL=5" },
];

/**
 * - `checkMailing` (before): what a writer may change at a mailing in its state; the attributes
 *   of older versions are the module's; `fourEyes` stays on; no delete with prepared mails or once
 *   approved.
 * - `checkModuleOnly` (before): the subtypes of the state, the rows without a mail and the
 *   progress are the module's, but
 *   a writer may detach `Preparing` and attach `Discarding`, and author and approver attach,
 *   detach and set `final` at `Stopping`; an update that writes other types of the mailing
 *   passes.
 * - `checkRecipient` (before): `massmail:Recipient` is the module's; an update of a mail that
 *   does not write it passes (`mail` sending or cancelling); `mail:SendOrder` by any account,
 *   but only at a mailing that is approved (or was approved by 0.3.0); `mail:DepositOrder` never
 *   (seen through the `attach` hook, which runs for every type of the mail).
 * - `checkApproval` (before update and delete; transaction on create): an approval is the
 *   module's and stands only with the `Approved` of its mailing.
 * - `syncTask` (after): the task follows the state.
 * - `onStopping` (after): pauses or resumes the campaign at `mail`.
 * - `onDeleted` (after): a deleted mailing takes its list and progress with it.
 * - `onAssetCloned` (after create, with `clonedFrom`): a cloned asset names the mailing or
 *   letterhead it hangs at as its `ownerId` (`ownerId` is not taken over by a clone).
 * - `checkTask`, `checkDeliveries` (transaction): the task fits the state; one mail or row
 *   without a mail per line, as many as the list has rows.
 * - `upgradeStock` (lifecycle `upgrade`): mailings of older versions into this form.
 *
 * How the kernel runs them: `update` and `delete` run the hooks of every type the object carries
 * (`op.types` names what is written); attaching a type runs the `attach` hooks of every type of
 * the object (`typeName` the type attached) and the `create` hooks of the type attached (`op.op`
 * `attach`); detaching likewise `detach` and `delete` (`op.op` `detach`).
 */
export const hooks: HookDef[] = [
  { type: "massmail:Mailing", on: "create", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "update", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "delete", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "mailbox", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "mailbox", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "letterhead", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "letterhead", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "link", end: "list", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "unlink", end: "list", phase: "before", op: "checkMailing" },
  { type: "massmail:Mailing", on: "update", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "attach", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "detach", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "link", end: "mailbox", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "unlink", end: "mailbox", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "link", end: "letterhead", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "unlink", end: "letterhead", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "link", end: "list", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "unlink", end: "list", phase: "after", op: "syncTask" },
  { type: "massmail:Mailing", on: "delete", phase: "after", op: "onDeleted" },
  { type: "massmail:Asset", on: "create", phase: "after", op: "onAssetCloned" },
  { type: "massmail:Mailing", phase: "transaction", op: "checkTask" },
  { type: "massmail:Preparing", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Preparing", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Preparing", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Prepared", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Prepared", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Prepared", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Discarding", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Discarding", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Discarding", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Approved", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Approved", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Approved", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:HandOver", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:HandOver", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:HandOver", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Stopping", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Stopping", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Stopping", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Closed", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Closed", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Closed", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Progress", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Progress", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Progress", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Row", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Row", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Row", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "massmail:Row", phase: "transaction", on: ["create"], op: "checkDeliveries" },
  { type: "massmail:Stopping", on: "create", phase: "after", op: "onStopping" },
  { type: "massmail:Stopping", on: "delete", phase: "after", op: "onStopping" },
  { type: "massmail:Recipient", on: "create", phase: "before", op: "checkRecipient" },
  { type: "massmail:Recipient", on: "update", phase: "before", op: "checkRecipient" },
  { type: "massmail:Recipient", on: "delete", phase: "before", op: "checkRecipient" },
  { type: "massmail:Recipient", on: "attach", phase: "before", op: "checkRecipient" },
  { type: "massmail:Recipient", phase: "transaction", on: ["create", "attach"], op: "checkDeliveries" },
  { type: "massmail:Approval", on: "update", phase: "before", op: "checkApproval" },
  { type: "massmail:Approval", on: "delete", phase: "before", op: "checkApproval" },
  { type: "massmail:Approval", phase: "transaction", on: ["create"], op: "checkApproval" },
  { on: "upgrade", op: "upgradeStock" },
];
