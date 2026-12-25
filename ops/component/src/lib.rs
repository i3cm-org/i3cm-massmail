//! The massmail module's code as a WebAssembly component (world `i3cm:module`): dispatches
//! operations and hooks by name to `massmail-logic` (`massmail_logic::operation`), with the
//! kernel's connection as host. The carrier is `massmail:system`. An unknown operation name gives
//! `massmail.unknown_operation`; parameters that are not JSON count as none. What would hold an
//! object before it is deleted is asked through the kernel's `blockers` (not offered yet).

wit_bindgen::generate!({ path: "../wit", world: "module" });

use serde_json::{Value, json};

struct Massmail;

struct Kernel<'a>(&'a Connection);

const CARRIER: &str = "massmail:system";

fn parse(text: String) -> Result<Value, String> {
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

impl Kernel<'_> {
    fn system(&self) -> Result<Connection, String> {
        self.0.impersonate(CARRIER)
    }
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
        parse(self.system()?.order(&ops.to_string())?)
    }

    /// Waiting for the kernel's host function `blockers(ids)` (read only, as the carrier): until
    /// the WIT offers it, every question fails with `massmail.kernel_lacks_blockers`, so the module
    /// deletes nothing it could not ask about. With the function this becomes
    /// `parse(self.system()?.blockers(&serde_json::to_string(ids)?)?)`.
    fn blockers_as_system(&self, ids: &[String]) -> Result<Value, String> {
        Err(massmail_logic::error(
            massmail_logic::references::LACKS_BLOCKERS,
            "the kernel cannot tell what holds an object before it is deleted",
            json!({ "count": ids.len(), "hint": "install a kernel with the host function blockers" }),
        ))
    }

    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        parse(self.system()?.get(id)?)
    }

    fn query_as_system(&self, type_: &str, filter: &Value) -> Result<Value, String> {
        parse(self.system()?.query(type_, &filter.to_string())?)
    }

    fn upload(&self, ticket: &str) -> Result<Vec<u8>, String> {
        self.0.upload(ticket)
    }

    fn put_upload_as_system(&self, bytes: &[u8]) -> Result<String, String> {
        self.system()?.put_upload(bytes)
    }

    fn content_ticket_as_system(&self, id: &str) -> Result<String, String> {
        self.system()?.content_ticket(id)
    }

    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        self.0.content(id)
    }

    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String> {
        self.system()?.content(id)
    }

    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.0.may(id, art, None)
    }

    fn call(&self, op: &str, params: &Value) -> Result<Value, String> {
        parse(self.0.call(op, &params.to_string())?)
    }

    fn call_as_system(&self, op: &str, params: &Value) -> Result<Value, String> {
        parse(self.system()?.call(op, &params.to_string())?)
    }

    fn generator(&self, request: &Value) -> Result<Value, String> {
        parse(self.0.generator(&request.to_string())?)
    }

    fn me(&self) -> String {
        self.0.me()
    }

    fn carrier(&self) -> Result<String, String> {
        Ok(self.system()?.me())
    }

    fn is_system(&self) -> Result<bool, String> {
        Ok(self.0.me() == self.system()?.me())
    }

    fn rooms(&self) -> Result<Value, String> {
        parse(self.0.rooms()?)
    }
}

impl Guest for Massmail {
    fn run(conn: &Connection, op: String, params: String) -> Result<String, String> {
        let params: Value = serde_json::from_str(&params).unwrap_or(Value::Null);
        let host = Kernel(conn);
        let Some(f) = massmail_logic::operation(&op) else {
            return Err(massmail_logic::error(
                "massmail.unknown_operation",
                "no such operation",
                json!({ "op": op, "hint": "see the operations in i3cm/module.ts" }),
            ));
        };
        f(&host, &params).map(|v| v.to_string())
    }
}

export!(Massmail);
