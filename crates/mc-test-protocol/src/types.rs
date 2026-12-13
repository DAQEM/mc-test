use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Server,
    Client,
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Role::Server => write!(f, "server"),
            Role::Client => write!(f, "client"),
        }
    }
}

impl FromStr for Role {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "server" => Ok(Role::Server),
            "client" => Ok(Role::Client),
            other => Err(format!("unknown side/role '{other}' (expected 'server' or 'client')")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Loader {
    Fabric,
    NeoForge,
}

impl fmt::Display for Loader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Loader::Fabric => write!(f, "fabric"),
            Loader::NeoForge => write!(f, "neoforge"),
        }
    }
}

impl FromStr for Loader {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "fabric" => Ok(Loader::Fabric),
            "neoforge" => Ok(Loader::NeoForge),
            other => Err(format!("unknown loader '{other}' (expected 'fabric' or 'neoforge')")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModInfo {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapturedError {
    pub level: String,
    pub logger: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub throwable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemStackSnapshot {
    pub slot: i32,
    pub item: String,
    pub count: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub components: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectSnapshot {
    pub id: String,
    pub amplifier: i32,
    pub duration: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntitySnapshot {
    pub uuid: String,
    #[serde(rename = "type")]
    pub entity_type: String,
    pub pos: [f64; 3],
    pub velocity: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nbt: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerSnapshot {
    pub name: String,
    pub uuid: String,
    pub pos: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub health: f32,
    pub food: i32,
    pub xp_level: i32,
    pub xp_total: i32,
    pub gamemode: String,
    pub dimension: String,
    #[serde(default)]
    pub inventory: Vec<ItemStackSnapshot>,
    #[serde(default)]
    pub armor: Vec<ItemStackSnapshot>,
    #[serde(default)]
    pub effects: Vec<EffectSnapshot>,
    #[serde(default)]
    pub advancements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientPlayerSnapshot {
    pub name: String,
    pub uuid: String,
    pub pos: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub health: f32,
    pub dimension: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_class: Option<String>,
    #[serde(default)]
    pub inventory: Vec<ItemStackSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetSnapshot {
    pub class_name: String,
    pub message: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub active: bool,
    pub visible: bool,
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockSnapshot {
    pub block: String,
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nbt: Option<Value>,
}

/// Server-push notification payloads sent from mc-test-agent to Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params")]
pub enum RpcEvent {
    #[serde(rename = "event.log_error")]
    LogError(CapturedError),
    #[serde(rename = "event.uncaught_exception")]
    UncaughtException {
        thread: String,
        message: String,
        stacktrace: String,
    },
    #[serde(rename = "event.chat")]
    Chat {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_json: Option<Value>,
    },
    #[serde(rename = "event.screen_changed")]
    ScreenChanged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    #[serde(rename = "event.player_joined")]
    PlayerJoined { name: String, uuid: String },
    #[serde(rename = "event.player_left")]
    PlayerLeft { name: String, uuid: String },
}
