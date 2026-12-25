import { ns, indexed, unique, Ref, DateTime } from "@i3cm/lib";

/** The mailbox a mailing is sent from: only the attributes massmail reads (stand-in, see module.ts). */
@ns("mail")
export class Mailbox {
  @indexed name!: string;
  @indexed account!: string;
  smtpAccount?: string;
  sendFrom?: string;
}

/** The campaign of a mailing at a mailbox: only what massmail reads (stand-in). */
@ns("mail")
export class Campaign {
  @indexed mailing!: string;
  @indexed queueMailbox!: string;
  @unique @indexed slot!: string;
  paused?: boolean;
  cancelled?: boolean;
}

/** A mail: only the attributes massmail reads (stand-in). */
@ns("mail")
export class Mail {
  title?: string;
  @indexed campaign?: string;
  campaignRef?: Ref<Campaign, "mails">;
  @indexed campaignKey?: string;
  @indexed campaignSlot?: string;
  @indexed queueMailbox?: string;
  @indexed sendStatus?: string;
  inWindow?: boolean;
}

/** The order to send a mail (stand-in). */
@ns("mail")
export class SendOrder {
  @indexed since?: DateTime;
}

/** What happened to the sending of a mail: only what massmail reads (stand-in). */
@ns("mail")
export class SendLog {
  @indexed outcome?: string;
}

/** The order to put a mail into the archive (stand-in). */
@ns("mail")
export class DepositOrder {
  @indexed since?: DateTime;
}

/**
 * Marker: whoever holds `create` on it at the room of a mail of a campaign (the carrier of a
 * mailing module) may still write that mail before it is sent (stand-in).
 */
@ns("mail")
export class CampaignWrite {
  note?: string;
}

/** An attachment of a mail: named in the rights of the carrier only (stand-in). */
@ns("mail")
export class MailAttachment {
  filename?: string;
}
