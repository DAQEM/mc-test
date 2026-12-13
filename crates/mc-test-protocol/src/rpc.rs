use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::{Loader, Role};
use crate::READY_MARKER;

pub const JSONRPC_VERSION: &str = "2.0";

pub mod error_codes {
    pub const PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL_ERROR: i32 = -32603;
    pub const UNAUTHORIZED: i32 = -32001;
    pub const GAME_STATE_ERROR: i32 = -32010;
    pub const TIMEOUT_ERROR: i32 = -32011;
    pub const MIXIN_AUDIT_ERROR: i32 = -32012;
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RpcId {
    Number(u64),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: RpcId,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl JsonRpcRequest {
    pub fn new(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id: RpcId::Number(id),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Option<RpcId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// Incoming frame on the WebSocket connection (either a response to an RPC request or a server-push notification).
#[derive(Debug, Clone, PartialEq)]
pub enum IncomingMessage {
    Response(JsonRpcResponse),
    Notification(JsonRpcNotification),
}

impl IncomingMessage {
    pub fn parse(raw: &str) -> Result<Self, serde_json::Error> {
        let value: Value = serde_json::from_str(raw)?;
        if value.get("method").is_some() && value.get("id").is_none() {
            Ok(Self::Notification(serde_json::from_value(value)?))
        } else {
            Ok(Self::Response(serde_json::from_value(value)?))
        }
    }
}

/// Machine-parseable readiness payload emitted on stdout:
/// `[MC_TEST_READY] {"role":"server","port":54321,"loader":"fabric","mc_version":"26.3"}`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadySignal {
    pub role: Role,
    pub port: u16,
    pub loader: Loader,
    pub mc_version: String,
}

impl ReadySignal {
    /// Extract and parse a `ReadySignal` from a stdout line if it contains `[MC_TEST_READY]`.
    pub fn parse_line(line: &str) -> Option<Result<Self, serde_json::Error>> {
        let idx = line.find(READY_MARKER)?;
        let rest = line[idx + READY_MARKER.len()..].trim();
        Some(serde_json::from_str(rest))
    }

    pub fn format_line(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string());
        format!("{READY_MARKER} {json}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_ready_signal_with_log_prefix() {
        let line = "[08:40:12] [main/INFO] (mc-test-agent): [MC_TEST_READY] {\"role\":\"server\",\"port\":54321,\"loader\":\"fabric\",\"mc_version\":\"26.3\"}";
        let signal = ReadySignal::parse_line(line).expect("marker present").expect("valid json");
        assert_eq!(signal.role, Role::Server);
        assert_eq!(signal.port, 54321);
        assert_eq!(signal.loader, Loader::Fabric);
        assert_eq!(signal.mc_version, "26.3");
    }

    #[test]
    fn distinguishes_response_and_notification() {
        let resp = r#"{"jsonrpc":"2.0","id":7,"result":{"ok":true}}"#;
        match IncomingMessage::parse(resp).unwrap() {
            IncomingMessage::Response(r) => {
                assert_eq!(r.id, Some(RpcId::Number(7)));
                assert_eq!(r.result, Some(json!({"ok": true})));
            }
            _ => panic!("expected response"),
        }

        let notif = r#"{"jsonrpc":"2.0","method":"event.chat","params":{"text":"hello"}}"#;
        match IncomingMessage::parse(notif).unwrap() {
            IncomingMessage::Notification(n) => {
                assert_eq!(n.method, "event.chat");
                assert_eq!(n.params, json!({"text": "hello"}));
            }
            _ => panic!("expected notification"),
        }
    }
}
