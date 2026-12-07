# Decisions

Decisions that shape the module, in the format of MADR (Markdown Architectural Decision Records).
Each record states its context, the decision, the alternatives considered and the consequences. A
record is not rewritten in substance: a later decision supersedes it and the old record points to
its successor. "Implementation planned" marks a decision taken for the next milestone that is not
yet on `main`.

New records start from [the template](0000-template.md).

| Record | Decision | Status |
|---|---|---|
| [0001](0001-one-function-builds-every-mail.md) | One function builds every mail | accepted (implementation planned) |
| [0002](0002-only-a-person-approves.md) | Only a person approves a mailing | accepted |
| [0003](0003-the-module-owns-the-state.md) | The module owns the state of a mailing | accepted |
| [0004](0004-the-approval-is-bound-to-what-was-built.md) | The approval is bound to what was built | accepted |
| [0005](0005-a-thin-layer-over-mail.md) | A thin layer over the mail module | accepted (implementation planned) |
| [0006](0006-provider-events-in-their-own-module.md) | Provider events in a module of their own | accepted (implementation planned) |
| [0007](0007-no-credentials-in-the-module.md) | The module holds no credentials and opens no connection | accepted |
