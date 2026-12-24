# Changelog

## 0.4.0 (unreleased)

The module prepares finished mails at the module `mail` and hands them over by an order on each
mail; the state of a mailing is no attribute any more but the subtypes attached to it. Requires
kernel 0.13.0 (pre-releases of 0.13.0 count), `mail` with `compose` of a finished message,
`mail:SendOrder` and the campaign operations (`pauseCampaign`, `resumeCampaign`,
`cancelCampaign`, `deleteCampaign`), `tasks`, and the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones) for every list of more than 25 rows and
for every hand-over. The details are in
[the breaking changes](docs/developer/operations.md#breaking-changes-against-030).

### Breaking

1. The recipient list is an object of its own, `massmail:RecipientList`, linked from the mailing
   (`list`). `acceptList` takes it in (`loadRecipients` stays as another name for it) and answers
   `{mailing, list, state, prepared}`.
2. The preparation makes one mail per row at `mail` (`mail:compose` with the finished message,
   `campaign` the mailing, `campaignKey` the line), carrying the subtype `massmail:Recipient`.
   `massmail:Delivery` is no longer written; it stays for frozen mailings of older versions.
3. The state of a mailing follows from its subtypes `massmail:Preparing`, `Prepared`,
   `Discarding`, `Approved`, `HandOver`, `Stopping` and `Closed`. `status`, `rows`,
   `checkedSeq`, `handedSeq`, `generator` and the other state attributes are deprecated, written
   by the module only, and emptied at open mailings by the upgrade.
4. `approve` attaches `Approved` and `HandOver`; the operations drone hands the mails over
   (`stepHandOver`) by attaching `mail:SendOrder`. There is no generator and no call of
   `mail:sendRendered` any more. `approve` takes no `autoSend`.
5. `stop`, `resume` and `stepCancel` replace `cancel`: stopping is the subtype `Stopping`, which
   pauses the campaign at `mail`; with `final` the drone withdraws the mails not yet sent in
   sections and the mailing is closed. `sendBatch`, `cancel`, `acknowledge` and `renderBatch`
   answer `massmail.unknown_operation`.
6. `discard` (or attaching `Discarding`) removes prepared mails again, then leaves a draft,
   prepares anew or deletes the mailing. A mailing with prepared mails is not deleted directly
   (`massmail.has_deliveries`).
7. Errors of the list as a whole stand at `Preparing.listError` and give the author the task
   `fix_list`. Failed work is counted by the kernel (`<Type>Failure`), not by the module; it
   gives no task. `failPrepare` and the new `failStep` count nothing and answer
   `{rolledBack: false}`.
8. Tasks: `fix_list`, `fix_rows`, `prepare_again`, `approve`, `closed`. They follow the state
   through an object hook; a transaction hook checks that the task fits the state.
9. New profile `handover` (operations drone: hand-over and ending); `preparer` also covers
   discarding. `author` and `approver` may stop, resume and end. The approver needs no right to
   send at `mail` any more.
10. A closed mailing is frozen once its closing task is done.
11. `minKernel` 0.13.0; the component uses the module interface 0.12.0.

### Added

- `progress` shows `state`, the subtypes with their numbers, the progress of the last work
  (`massmail:Progress`) and the task.
- The schedule `watch` closes mailings whose mails are all out, freezes closed ones after their
  task, and brings tasks in step after changes no hook sees (a new version of the letterhead).
- The lifecycle hook `upgradeStock` brings mailings of 0.3.0 and earlier into this form.

### Known limits of this version

- The preparation and the hand-over run portion by portion, each portion one order: prepared
  mails are visible at `mail` before the preparation is complete, and a hand-over stopped in the
  middle has handed over the portions before. One transaction over all portions follows when the
  kernel gives module code a transaction of its own.
- Module code cannot yet report a failure to the kernel (`fail`): a step that fails for good
  answers an error with `params.final`.
- The numbers of a mailing are counted by reading its mails page by page.
- The kernel does not check the version of `mail`: the module needs one with `compose` of a
  finished message, `mail:SendOrder` and the campaign operations.

## 0.3.0

A list is taken in with one call and prepared in portions by the operations drone of
[i3cm-drones](https://github.com/i3cm-org/i3cm-drones) (0.4.0 or later) or by hand. Requires
kernel 0.12.8, `tasks` 0.7.0-alpha.11 and `mail` 0.13.6 or later.

### Breaking

1. `loadRecipients` is called once and answers `{mailing, prepare, task?}`. `rows`, `loaded`,
   `left`, `skipped`, `columns` and `fields` are no longer in the answer; `progress` tells them.
2. `loadRecipients` without `upload` is `massmail.bad_params`.
3. `loadRecipients` no longer refuses a faulty list. `massmail.bad_list`, `bad_rows`,
   `missing_columns` and `too_many_rows` stand as the error state of the preparation in
   `prepare.error`. A list over 16 MiB is `massmail.list_too_large` there.
4. `renderBatch` is gone and answers `massmail.unknown_operation`. The preparation checks the
   mails; `prepare` asks for a check again, `stepPrepare` does it by hand.
5. Without the operations drone and without `stepPrepare` by hand, a list of more than 25 rows (or
   256 KiB) is not loaded.
6. A second list is taken as long as no row is created.
7. The status `rendering` is no longer written; `progress` shows the check in `prepare`.
8. During a portion of the drone, a write of the mailing, `cancel` included, fails with
   `lock.held` and is repeated.
9. `approve` refuses with `massmail.loading` while the preparation runs, and with
   `massmail.changed` once someone changed the template after the check.
10. The first `cancel` answers `more: true` also when only the part of the preparation or a task is
    left to detach.
11. `requires` names `tasks`.
12. The profiles `reader`, `author`, `approver` and `keeper` carry rights at `tasks:Task` and
    `massmail:Preparing`. New is `preparer`, for the account of the operations drone.
13. New state attributes, written by the module only: `checkFailed`, `failedRows`, `failedAckAt`,
    `handRestingSince`, `taskDue`; new part type `massmail:Preparing`. `listOptions` carries
    `filename` and `mediaType`; `listSha256` is the kernel's value.
14. The module has a schedule (`watch`, hourly).
15. A mailing can carry a `tasks:Task`; its `subject` names the state and a detail, not the
    mailing.
16. Values under `tasks:Task` at a mailing pass the hook of the mailing.

### Added

- `prepare`, `stepPrepare`, `failPrepare`, `acknowledge`; `progress` answers `prepare`.
- Tasks of the module `tasks` follow the state of a mailing.
- The hourly check `watch`.

The details: [docs/developer/operations.md](docs/developer/operations.md#breaking-changes-against-020).

## 0.2.0

The module hands approved mails to `mail:sendRendered` and has no sending queue of its own; the
SES events moved to the module `mail-ses`. Breaking against 0.1.0, see
[docs/developer/operations.md](docs/developer/operations.md#breaking-changes-against-010).
