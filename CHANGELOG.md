# Changelog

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
