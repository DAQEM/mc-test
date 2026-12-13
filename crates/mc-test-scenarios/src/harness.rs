use anyhow::Result;
use mc_test_core::{DisplayConfig, GradleLaunchConfig, RpcClient, TestCluster};
use mc_test_protocol::{
    ChatSendParams, ClientConnectParams, ClientConnectResult, ClientPlayerQueryResult,
    GetBlockParams, GetBlockResult, KeyInputParams, Loader, MoveInputParams, MoveInputResult,
    PlayerNameParams, PlayerQueryResult, Role, RunCommandParams, RunCommandResult,
    ScreenInspectResult, ScreenshotParams, ScreenshotResult, SetBlockParams,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Ergonomic Rust async SDK for writing programmatic in-game integration tests against real
/// Minecraft servers and clients.
pub struct McHarness {
    pub cluster: TestCluster,
    repo_dir: PathBuf,
    mc_version: String,
    headed: bool,
}

impl McHarness {
    pub fn new(repo_dir: impl Into<PathBuf>, loader: Loader, mc_version: impl Into<String>) -> Result<Self> {
        let cluster = TestCluster::new(loader, &format!("harness-{loader}"))?;
        Ok(Self {
            cluster,
            repo_dir: repo_dir.into(),
            mc_version: mc_version.into(),
            headed: false,
        })
    }

    pub fn headed(mut self, headed: bool) -> Self {
        self.headed = headed;
        self
    }

    pub async fn start_server(&mut self) -> Result<()> {
        let cfg = GradleLaunchConfig::new(
            self.repo_dir.clone(),
            self.cluster.loader,
            Role::Server,
            &self.mc_version,
        );
        self.cluster.start_gradle_server(cfg).await
    }

    pub async fn restart_server(&mut self) -> Result<()> {
        self.cluster.restart_server().await
    }

    pub async fn start_client(&mut self, name: &str) -> Result<()> {
        let cfg = GradleLaunchConfig::new(
            self.repo_dir.clone(),
            self.cluster.loader,
            Role::Client,
            &self.mc_version,
        );
        let dcfg = DisplayConfig {
            headed: self.headed,
            ..DisplayConfig::default()
        };
        self.cluster.start_gradle_client(name, cfg, &dcfg).await
    }

    pub async fn connect_client(&self, name: &str) -> Result<ClientConnectResult> {
        let port = self
            .cluster
            .server_port()
            .ok_or_else(|| anyhow::anyhow!("Server not started"))?;
        self.client(name)?
            .call(
                "client.connect",
                &ClientConnectParams {
                    host: "127.0.0.1".into(),
                    port,
                    username: Some(name.into()),
                    timeout_ms: Some(30_000),
                },
            )
            .await
    }

    pub fn server(&self) -> Result<&RpcClient> {
        self.cluster.server_rpc()
    }

    pub fn client(&self, name: &str) -> Result<&RpcClient> {
        self.cluster.client_rpc(name)
    }

    pub async fn run_command(&self, command: &str) -> Result<RunCommandResult> {
        self.server()?
            .call(
                "server.run_command",
                &RunCommandParams {
                    command: command.into(),
                    as_player: None,
                },
            )
            .await
    }

    pub async fn set_block(&self, pos: [i32; 3], block: &str) -> Result<()> {
        let _: Value = self
            .server()?
            .call(
                "server.world.set_block",
                &SetBlockParams {
                    pos,
                    block: block.into(),
                    properties: None,
                    dimension: None,
                },
            )
            .await?;
        Ok(())
    }

    pub async fn get_block(&self, pos: [i32; 3]) -> Result<GetBlockResult> {
        self.server()?
            .call(
                "server.world.get_block",
                &GetBlockParams {
                    pos,
                    dimension: None,
                },
            )
            .await
    }

    pub async fn query_server_player(&self, name: &str) -> Result<PlayerQueryResult> {
        self.server()?
            .call("server.player.query", &PlayerNameParams { name: name.into() })
            .await
    }

    pub async fn query_client_player(&self, name: &str) -> Result<ClientPlayerQueryResult> {
        self.client(name)?
            .call("client.player.query", &json!({}))
            .await
    }

    pub async fn send_chat(&self, client: &str, message: &str) -> Result<()> {
        let _: Value = self
            .client(client)?
            .call(
                "client.chat.send",
                &ChatSendParams {
                    message: message.into(),
                },
            )
            .await?;
        Ok(())
    }

    pub async fn move_client(&self, client: &str, input: MoveInputParams) -> Result<MoveInputResult> {
        self.client(client)?.call("client.input.move", &input).await
    }

    pub async fn tap_key(&self, client: &str, key: &str) -> Result<()> {
        let _: Value = self
            .client(client)?
            .call(
                "client.input.key",
                &KeyInputParams {
                    key: key.into(),
                    action: "tap".into(),
                    modifiers: None,
                    hold_ticks: Some(1),
                },
            )
            .await?;
        Ok(())
    }

    pub async fn inspect_screen(&self, client: &str) -> Result<ScreenInspectResult> {
        self.client(client)?
            .call("client.screen.inspect", &json!({}))
            .await
    }

    pub async fn screenshot(&self, client: &str, path: &Path) -> Result<ScreenshotResult> {
        self.client(client)?
            .call(
                "client.screenshot",
                &ScreenshotParams {
                    path: path.to_string_lossy().to_string(),
                    downscale: Some(1),
                },
            )
            .await
    }

    pub async fn shutdown(self) -> Result<()> {
        self.cluster.shutdown().await
    }
}
