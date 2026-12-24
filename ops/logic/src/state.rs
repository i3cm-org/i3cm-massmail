//! The state of a mailing. There is no state field: the state follows from the subtypes attached
//! to the mailing, read in this order (the first that applies counts):
//!
//! | state | subtypes |
//! |---|---|
//! | `closed` | `massmail:Closed` |
//! | `ending` | `massmail:Stopping` with `final` |
//! | `stopped` | `massmail:Stopping` |
//! | `handover_failed` | `massmail:HandOver` with its failure type |
//! | `handing_over` | `massmail:Approved` and `massmail:HandOver` |
//! | `sending` | `massmail:Approved` |
//! | `discard_failed` | `massmail:Discarding` with its failure type |
//! | `discarding` | `massmail:Discarding` |
//! | `prepare_failed` | `massmail:Preparing` with `listError` or its failure type |
//! | `preparing` | `massmail:Preparing` |
//! | `changed` | `massmail:Prepared` whose `input` differs from the inputs now |
//! | `checked_with_errors` | `massmail:Prepared` with `errorRows` above 0 |
//! | `checked` | `massmail:Prepared` |
//! | `draft` | none of these |
//!
//! "Changed" needs the fingerprint of the inputs now (`mailing::input_fingerprint`); without it
//! a prepared mailing counts as checked.

use serde_json::Value;

use crate::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Draft,
    Preparing,
    PrepareFailed,
    Checked,
    CheckedWithErrors,
    Changed,
    Discarding,
    DiscardFailed,
    HandingOver,
    HandOverFailed,
    Sending,
    Stopped,
    Ending,
    Closed,
}

impl State {
    /// The key of the state, as `progress` names it.
    pub fn key(self) -> &'static str {
        match self {
            State::Draft => "draft",
            State::Preparing => "preparing",
            State::PrepareFailed => "prepare_failed",
            State::Checked => "checked",
            State::CheckedWithErrors => "checked_with_errors",
            State::Changed => "changed",
            State::Discarding => "discarding",
            State::DiscardFailed => "discard_failed",
            State::HandingOver => "handing_over",
            State::HandOverFailed => "handover_failed",
            State::Sending => "sending",
            State::Stopped => "stopped",
            State::Ending => "ending",
            State::Closed => "closed",
        }
    }

    /// Whether the template, the list and the letterhead may change: in a draft, after a failed
    /// preparation, and in the states of a prepared mailing not yet approved (it is "changed"
    /// then).
    pub fn editable(self) -> bool {
        matches!(
            self,
            State::Draft
                | State::PrepareFailed
                | State::Checked
                | State::CheckedWithErrors
                | State::Changed
        )
    }

    /// Whether the mailing is approved: from then on only stopping, resuming and ending.
    pub fn approved(self) -> bool {
        matches!(
            self,
            State::HandingOver
                | State::HandOverFailed
                | State::Sending
                | State::Stopped
                | State::Ending
                | State::Closed
        )
    }
}

/// The state of a mailing from its view; `input` is the fingerprint of its inputs now, if known.
pub fn state(view: &Value, input: Option<&str>) -> State {
    let flag = |t: &str, k: &str| {
        part(view, t)
            .and_then(|a| a.get(k))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    if has(view, CLOSED) {
        return State::Closed;
    }
    if has(view, STOPPING) {
        return if flag(STOPPING, "final") {
            State::Ending
        } else {
            State::Stopped
        };
    }
    if has(view, APPROVED) {
        return match (has(view, HANDOVER), has(view, HANDOVER_FAILURE)) {
            (true, true) => State::HandOverFailed,
            (true, false) => State::HandingOver,
            _ => State::Sending,
        };
    }
    if has(view, DISCARDING) {
        return if has(view, DISCARDING_FAILURE) {
            State::DiscardFailed
        } else {
            State::Discarding
        };
    }
    if has(view, PREPARING) {
        let list_error = part(view, PREPARING).is_some_and(|a| attr_str(a, "listError").is_some());
        return if list_error || has(view, PREPARING_FAILURE) {
            State::PrepareFailed
        } else {
            State::Preparing
        };
    }
    if let Some(p) = part(view, PREPARED) {
        if let Some(now) = input
            && attr_str(p, "input").as_deref() != Some(now)
        {
            return State::Changed;
        }
        return if attr_u64(p, "errorRows") > 0 {
            State::CheckedWithErrors
        } else {
            State::Checked
        };
    }
    State::Draft
}
