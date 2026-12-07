import { ns, indexed } from "@i3cm/lib";

/** The mailbox a mailing is sent from: only the attributes massmail reads (stand-in, see module.ts). */
@ns("mail")
export class Mailbox {
  @indexed name!: string;
  @indexed account!: string;
  smtpAccount?: string;
  sendFrom?: string;
}
