import type { ProfileDef } from "@i3cm/lib";

/**
 * A stand-in for the module `mail`, for the type check in CI only. massmail requires `mail`, and
 * typecat needs every required module in the same run; the real module is not published as a
 * package yet. This stand-in declares only what massmail refers to (`mail:Mailbox`,
 * `mail:Mail`, `mail:Campaign`, `mail:SendOrder`, `mail:SendLog`, `mail:DepositOrder`, `mail:CampaignWrite`, `mail:MailAttachment` and the
 * attributes it reads). `dms:Document`, which the carrier's rights name as well, has no stand-in:
 * rights are checked against the catalog when the module is installed, where `dms` is present
 * (`mail` requires it). It is never packed or installed; replace it by the published package of
 * `mail` (input `module-deps` of the CI) as soon as there is one.
 */
export const module = { name: "mail", requires: ["base"] };
export const rooms: string[] = ["mail"];
export const profiles: ProfileDef[] = [];
