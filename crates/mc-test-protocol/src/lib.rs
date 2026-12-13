pub mod methods;
pub mod rpc;
pub mod types;

pub use methods::*;
pub use rpc::*;
pub use types::*;

/// Prefix written to stdout by mc-test-agent once its localhost WebSocket RPC server is bound.
pub const READY_MARKER: &str = "[MC_TEST_READY]";

/// Protocol version spoken between Rust orchestrator and Java mc-test-agent.
pub const PROTOCOL_VERSION: &str = "1.0";
