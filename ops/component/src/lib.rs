//! The massmail module's code as a WebAssembly component (world `i3cm:module`): dispatches
//! operations by name to `massmail-logic`, with the kernel's connection as host. The carrier is
//! `massmail:system`. An unknown operation name gives `massmail.unknown_operation`; parameters
//! that are not JSON count as none.

wit_bindgen::generate!({ path: "../wit", world: "module" });

use serde_json::{Value, json};

struct Massmail;

struct Kernel<'a>(&'a Connection);

const CARRIER: &str = "massmail:system";

fn parse(text: String) -> Result<Value, String> {
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

impl massmail_logic::Host for Kernel<'_> {
    fn get(&self, id: &str) -> Result<Value, String> {
        parse(self.0.get(id)?)
    }

    fn query(&self, type_: &str, filter: &Value) -> Result<Value, String> {
        parse(self.0.query(type_, &filter.to_string())?)
    }

    fn order(&self, ops: &Value) -> Result<Value, String> {
        parse(self.0.order(&ops.to_string())?)
    }

    fn order_as_system(&self, ops: &Value) -> Result<Value, String> {
        parse(self.0.impersonate(CARRIER)?.order(&ops.to_string())?)
    }

    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        parse(self.0.impersonate(CARRIER)?.get(id)?)
    }

    fn query_as_system(&self, type_: &str, filter: &Value) -> Result<Value, String> {
        parse(
            self.0
                .impersonate(CARRIER)?
                .query(type_, &filter.to_string())?,
        )
    }

    fn upload(&self, handle: &str) -> Result<Vec<u8>, String> {
        self.0.upload(handle)
    }

    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        self.0.content(id)
    }

    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String> {
        self.0.impersonate(CARRIER)?.content(id)
    }

    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.0.may(id, art)
    }

    fn may_as_system(&self, id: &str, art: &str) -> Result<bool, String> {
        self.0.impersonate(CARRIER)?.may(id, art)
    }

    fn call(&self, op: &str, params: &Value) -> Result<Value, String> {
        parse(self.0.call(op, &params.to_string())?)
    }

    fn generator(&self, request: &Value) -> Result<Value, String> {
        parse(self.0.generator(&request.to_string())?)
    }

    fn me(&self) -> String {
        self.0.me()
    }

    fn is_system(&self) -> Result<bool, String> {
        Ok(self.0.me() == self.0.impersonate(CARRIER)?.me())
    }

    fn rooms(&self) -> Result<Value, String> {
        parse(self.0.rooms()?)
    }
}

impl Guest for Massmail {
    fn run(conn: &Connection, op: String, params: String) -> Result<String, String> {
        use massmail_logic as m;
        let params: Value = serde_json::from_str(&params).unwrap_or(Value::Null);
        let host = Kernel(conn);
        let f = match op.as_str() {
            "createMailing" => m::create_mailing,
            "loadRecipients" => m::load_recipients,
            "preview" => m::preview,
            // gone since 0.3.0: answers massmail.unknown_operation with the way instead
            "renderBatch" => m::render_batch,
            "progress" => m::progress,
            "approve" => m::approve,
            "sendBatch" => m::send_batch,
            "cancel" => m::cancel,
            "acknowledge" => m::acknowledge,
            "prepare" => m::prepare,
            "stepPrepare" => m::step_prepare,
            "failPrepare" => m::fail_prepare,
            "checkPreparing" => m::check_preparing,
            "watch" => m::watch,
            "checkMailing" => m::check_mailing,
            "noteChange" => m::note_change,
            "checkRow" => m::check_row,
            "checkApproval" => m::check_approval,
            other => {
                return Err(m::error(
                    "massmail.unknown_operation",
                    "no such operation",
                    json!({ "op": other, "hint": "the operations are createMailing, loadRecipients, preview, prepare, stepPrepare, failPrepare, progress, approve, sendBatch, cancel and acknowledge" }),
                ));
            }
        };
        f(&host, &params).map(|v| v.to_string())
    }
}

export!(Massmail);
