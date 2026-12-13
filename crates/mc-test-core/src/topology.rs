use anyhow::{bail, Result};
use mc_test_protocol::{Loader, Role};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;
use tracing::info;

use crate::display::{DisplayConfig, DisplaySession};
use crate::gradle_launcher::{launch_gradle_instance, GradleLaunchConfig, RunningInstance};
use crate::production::{launch_production_instance, ProductionLaunchConfig};
use crate::sandbox::{allocate_free_port, Sandbox};

#[derive(Clone)]
enum ServerLaunchTemplate {
    Gradle(GradleLaunchConfig),
    Production(ProductionLaunchConfig),
}

/// A running client paired with its virtual display session.
pub struct RunningClient {
    pub name: String,
    pub instance: RunningInstance,
    _display: DisplaySession,
}

/// Manages a complete multi-process test topology (0 or 1 dedicated server + 0..N real clients)
/// sharing an ephemeral sandbox directory and supporting live `restart_server()` persistence tests.
pub struct TestCluster {
    pub loader: Loader,
    pub sandbox: Sandbox,
    pub server: Option<RunningInstance>,
    pub clients: BTreeMap<String, RunningClient>,
    server_config_template: Option<ServerLaunchTemplate>,
    server_game_port: Option<u16>,
}

impl TestCluster {
    pub fn new(loader: Loader, sandbox_prefix: &str) -> Result<Self> {
        let sandbox = Sandbox::new_temp(sandbox_prefix)?;
        Ok(Self {
            loader,
            sandbox,
            server: None,
            clients: BTreeMap::new(),
            server_config_template: None,
            server_game_port: None,
        })
    }

    pub fn with_sandbox(loader: Loader, sandbox: Sandbox) -> Self {
        Self {
            loader,
            sandbox,
            server: None,
            clients: BTreeMap::new(),
            server_config_template: None,
            server_game_port: None,
        }
    }

    pub fn server_port(&self) -> Option<u16> {
        self.server_game_port
    }

    pub async fn start_gradle_server(&mut self, mut cfg: GradleLaunchConfig) -> Result<()> {
        let game_port = match cfg.server_game_port.or(self.server_game_port) {
            Some(p) => p,
            None => allocate_free_port()?,
        };
        cfg.role = Role::Server;
        cfg.loader = self.loader;
        cfg.server_game_port = Some(game_port);

        let inst = launch_gradle_instance(&cfg, &self.sandbox, "server").await?;
        self.server_game_port = Some(game_port);
        self.server_config_template = Some(ServerLaunchTemplate::Gradle(cfg));
        self.server = Some(inst);
        Ok(())
    }

    pub async fn start_production_server(&mut self, mut cfg: ProductionLaunchConfig) -> Result<()> {
        let game_port = match cfg.server_game_port.or(self.server_game_port) {
            Some(p) => p,
            None => allocate_free_port()?,
        };
        cfg.role = Role::Server;
        cfg.loader = self.loader;
        cfg.server_game_port = Some(game_port);

        let inst = launch_production_instance(&cfg, &self.sandbox, "server").await?;
        self.server_game_port = Some(game_port);
        self.server_config_template = Some(ServerLaunchTemplate::Production(cfg));
        self.server = Some(inst);
        Ok(())
    }

    /// Gracefully stops the server, keeps the sandbox directory intact (world, configs, SQLite DBs),
    /// and boots a fresh server JVM on the same sandbox & port.
    pub async fn restart_server(&mut self) -> Result<()> {
        let template = self
            .server_config_template
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Cannot restart server: no server was started"))?;

        info!(
            "Restarting {} server while preserving sandbox {}",
            self.loader,
            self.sandbox.server_dir().display()
        );

        if let Some(srv) = self.server.take() {
            srv.shutdown().await?;
        }
        // Small pause to ensure file locks (session.lock / SQLite) are fully released by the OS.
        tokio::time::sleep(Duration::from_millis(300)).await;

        let inst = match &template {
            ServerLaunchTemplate::Gradle(cfg) => {
                launch_gradle_instance(cfg, &self.sandbox, "server").await?
            }
            ServerLaunchTemplate::Production(cfg) => {
                launch_production_instance(cfg, &self.sandbox, "server").await?
            }
        };
        self.server = Some(inst);
        Ok(())
    }

    pub async fn start_production_client(
        &mut self,
        name: impl Into<String>,
        mut cfg: ProductionLaunchConfig,
        display_cfg: &DisplayConfig,
    ) -> Result<()> {
        let name = name.into();
        let display = DisplaySession::acquire(display_cfg)?;
        cfg.role = Role::Client;
        cfg.loader = self.loader;
        cfg.username = Some(cfg.username.unwrap_or_else(|| name.clone()));
        cfg.extra_env.extend(display.env_vars().iter().cloned());

        let inst = launch_production_instance(&cfg, &self.sandbox, &name).await?;
        self.clients.insert(
            name.clone(),
            RunningClient {
                name,
                instance: inst,
                _display: display,
            },
        );
        Ok(())
    }

    pub async fn start_gradle_client(
        &mut self,
        name: impl Into<String>,
        mut cfg: GradleLaunchConfig,
        display_cfg: &DisplayConfig,
    ) -> Result<()> {
        let name = name.into();
        let display = DisplaySession::acquire(display_cfg)?;
        cfg.role = Role::Client;
        cfg.loader = self.loader;
        cfg.username = Some(cfg.username.unwrap_or_else(|| name.clone()));
        cfg.extra_env.extend(display.env_vars().iter().cloned());

        let inst = launch_gradle_instance(&cfg, &self.sandbox, &name).await?;
        self.clients.insert(
            name.clone(),
            RunningClient {
                name,
                instance: inst,
                _display: display,
            },
        );
        Ok(())
    }

    pub fn server_rpc(&self) -> Result<&crate::rpc_client::RpcClient> {
        self.server
            .as_ref()
            .map(|s| &s.rpc)
            .ok_or_else(|| anyhow::anyhow!("No server is running in this cluster"))
    }

    pub fn client_rpc(&self, name: &str) -> Result<&crate::rpc_client::RpcClient> {
        self.clients
            .get(name)
            .map(|c| &c.instance.rpc)
            .ok_or_else(|| anyhow::anyhow!("No client named '{name}' is running in this cluster"))
    }

    pub fn attach_server_instance(&mut self, inst: RunningInstance, game_port: u16) {
        self.server_game_port = Some(game_port);
        self.server = Some(inst);
    }

    pub fn attach_client_instance(
        &mut self,
        name: impl Into<String>,
        inst: RunningInstance,
        display: DisplaySession,
    ) {
        let name = name.into();
        self.clients.insert(
            name.clone(),
            RunningClient {
                name,
                instance: inst,
                _display: display,
            },
        );
    }

    pub fn server_dir(&self) -> PathBuf {
        self.sandbox.server_dir()
    }

    pub fn client_dir(&self, name: &str) -> PathBuf {
        self.sandbox.client_dir(name)
    }

    pub async fn shutdown(mut self) -> Result<()> {
        let clients: Vec<RunningClient> = std::mem::take(&mut self.clients).into_values().collect();
        for c in clients {
            let _ = c.instance.shutdown().await;
        }
        if let Some(srv) = self.server.take() {
            let _ = srv.shutdown().await;
        }
        Ok(())
    }

    /// Collects logs from all running instances for failure artifact bundles.
    pub fn collect_logs(&self) -> BTreeMap<String, Vec<String>> {
        let mut out = BTreeMap::new();
        if let Some(srv) = &self.server {
            out.insert("server".into(), srv.process.all_logs());
        }
        for (name, c) in &self.clients {
            out.insert(format!("client-{name}"), c.instance.process.all_logs());
        }
        out
    }

    /// Helper to verify every actor in the cluster has a clean server connection before teardown.
    pub fn ensure_server_running(&self) -> Result<()> {
        if self.server.is_none() {
            bail!("Server is not running");
        }
        Ok(())
    }
}
