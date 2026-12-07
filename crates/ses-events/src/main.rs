//! i3cm-ses-events: records what Amazon SES reports after sending (bounces, complaints,
//! deliveries, …) at the deliveries of the massmail module.
//!
//! SES publishes the events of a configuration set to an SNS topic, which an SQS queue
//! subscribes to. The drone receives from that queue, finds the delivery by the SES tag
//! `massmail-delivery` (set by the module when it builds the mail), calls
//! `massmail:recordEvent`, and deletes the message only after the kernel recorded it.
//!
//! ```text
//! i3cm-ses-events --server URL --token-file F --queue-url URL [--region R]
//!                 [--wait SECONDS] [--foreign keep|delete] [--once]
//! i3cm-ses-events --dry-run FILE
//! ```
//!
//! - `--token-file`: the drone's i3cm token (mode 0600); the account needs the profile
//!   `massmail:eventSink`.
//! - AWS keys from `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and optionally
//!   `AWS_SESSION_TOKEN`; the key needs `sqs:ReceiveMessage` and `sqs:DeleteMessage` on the queue.
//! - `--foreign`: SES events without the tag (other senders on the same configuration set) stay
//!   in the queue (`keep`, default) or are deleted.
//! - `--once`: one receive, then stop (for a timer instead of a service).
//! - `--dry-run FILE`: reads queue message bodies (a JSON array of strings, or one per line) and
//!   prints the `recordEvent` calls it would make; no network, no keys.
//!
//! Exit codes: 0 done, 2 wrong use, 3 the kernel refused the drone's access.

mod event;
mod kernel;
mod run;
mod sqs;

use std::time::Duration;

use run::Foreign;

struct Args {
    server: String,
    token_file: String,
    queue_url: String,
    region: Option<String>,
    wait: u32,
    foreign: Foreign,
    once: bool,
    dry_run: Option<String>,
}

fn die(msg: &str) -> ! {
    eprintln!("i3cm-ses-events: {msg}");
    std::process::exit(2)
}

fn args() -> Args {
    let mut a = Args { server: String::new(), token_file: String::new(), queue_url: String::new(), region: None, wait: 20, foreign: Foreign::Keep, once: false, dry_run: None };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut val = || it.next().unwrap_or_else(|| die(&format!("{k} needs a value")));
        match k.as_str() {
            "--server" => a.server = val(),
            "--token-file" => a.token_file = val(),
            "--queue-url" => a.queue_url = val(),
            "--region" => a.region = Some(val()),
            "--wait" => a.wait = val().parse().unwrap_or_else(|_| die("--wait takes seconds (0 to 20)")),
            "--foreign" => {
                a.foreign = match val().as_str() {
                    "keep" => Foreign::Keep,
                    "delete" => Foreign::Delete,
                    _ => die("--foreign takes keep or delete"),
                }
            }
            "--once" => a.once = true,
            "--dry-run" => a.dry_run = Some(val()),
            "-h" | "--help" => {
                println!("i3cm-ses-events --server URL --token-file F --queue-url URL [--region R] [--wait S] [--foreign keep|delete] [--once]\ni3cm-ses-events --dry-run FILE");
                std::process::exit(0)
            }
            other => die(&format!("unknown argument {other}")),
        }
    }
    a
}

fn read_token(path: &str) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match std::fs::metadata(path) {
            Ok(m) if m.permissions().mode() & 0o077 != 0 => die("the token file must not be readable by others (chmod 600)"),
            Err(_) => die("cannot read the token file"),
            _ => {}
        }
    }
    let t = std::fs::read_to_string(path).unwrap_or_else(|_| die("cannot read the token file"));
    let t = t.trim().to_string();
    if t.is_empty() {
        die("the token file is empty");
    }
    t
}

fn dry_run(path: &str) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| die("cannot read the dry-run file"));
    let bodies: Vec<String> = match serde_json::from_str::<Vec<String>>(&text) {
        Ok(v) => v,
        Err(_) => text.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect(),
    };
    let list: Vec<(String, String)> = bodies.into_iter().enumerate().map(|(i, b)| (format!("dry-{}", i + 1), b)).collect();
    for ((id, _), r) in list.iter().zip(run::dry(&list)) {
        match r {
            Ok(event::Parsed::Record(p)) => println!("{id}: recordEvent {p}"),
            Ok(event::Parsed::Foreign) => println!("{id}: no massmail-delivery tag (foreign)"),
            Ok(event::Parsed::Notice) => println!("{id}: SNS notice, would be deleted"),
            Err(e) => println!("{id}: {e}, would stay in the queue"),
        }
    }
}

fn main() {
    let a = args();
    if let Some(f) = &a.dry_run {
        dry_run(f);
        return;
    }
    if a.server.is_empty() || a.token_file.is_empty() || a.queue_url.is_empty() {
        die("give --server, --token-file and --queue-url (or --dry-run FILE)");
    }
    if a.wait > 20 {
        die("--wait is at most 20 seconds");
    }
    let kernel = kernel::Client::new(&a.server, read_token(&a.token_file)).unwrap_or_else(|e| die(&e));
    let queue = sqs::Sqs::new(&a.queue_url, a.region.as_deref()).unwrap_or_else(|e| die(&e));
    let mut log = |l: &str| eprintln!("i3cm-ses-events: {l}");
    loop {
        match run::round(&queue, &kernel, a.wait, a.foreign, &mut log) {
            Err(e) => {
                eprintln!("i3cm-ses-events: {e}");
                std::process::exit(3);
            }
            Ok(t) => {
                if t != run::Tally::default() {
                    eprintln!("i3cm-ses-events: {t:?}");
                }
                if a.once {
                    return;
                }
                // a round that received nothing returned after the long poll; one with messages
                // left in the queue waits a little so that a failing kernel is not hammered
                if t.kept > 0 {
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        }
    }
}
