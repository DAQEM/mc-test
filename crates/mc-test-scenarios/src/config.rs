use anyhow::{Context, Result};
use mc_test_core::GpuBackend;
use mc_test_protocol::Loader;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LauncherMode {
    #[default]
    GradleDev,
    Production,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LauncherConfig {
    #[serde(default)]
    pub mode: LauncherMode,
    #[serde(default)]
    pub fabric_project: Option<String>,
    #[serde(default)]
    pub neoforge_project: Option<String>,
    /// Explicit built mod jar paths for production mode (optional; auto-discovered from build/libs if omitted)
    #[serde(default)]
    pub fabric_jar: Option<String>,
    #[serde(default)]
    pub neoforge_jar: Option<String>,
    /// Extra dependency mods: local jar paths OR Maven coordinates (`group:artifact:version` or `loader:group:artifact:version`).
    #[serde(default)]
    pub extra_mods: Vec<String>,
    /// Loader-specific extra mods (`fabric: [...]`, `neoforge: [...]`).
    #[serde(default)]
    pub loader_extra_mods: BTreeMap<Loader, Vec<String>>,
    /// Extra Maven repository base URLs for production dependency resolution.
    #[serde(default)]
    pub maven_repos: Vec<String>,
    /// Optional Fabric Loader version override for production mode.
    #[serde(default)]
    pub fabric_loader_version: Option<String>,
    /// Optional NeoForge version override for production mode.
    #[serde(default)]
    pub neoforge_version: Option<String>,
    /// GPU backend hint for headless clients (`auto`, `opengl`, `vulkan`).
    #[serde(default)]
    pub backend: GpuBackend,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorPolicy {
    #[serde(default = "default_true")]
    pub fail_on_log_error: bool,
    #[serde(default)]
    pub ignore_patterns: Vec<String>,
}

impl Default for ErrorPolicy {
    fn default() -> Self {
        Self {
            fail_on_log_error: true,
            ignore_patterns: Vec::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_mc_version() -> String {
    "26.3".to_string()
}

fn default_loaders() -> Vec<Loader> {
    vec![Loader::Fabric, Loader::NeoForge]
}

fn default_timeout_secs() -> u64 {
    180
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuiteConfig {
    pub mod_id: String,
    #[serde(default = "default_mc_version")]
    pub mc_version: String,
    #[serde(default = "default_loaders")]
    pub loaders: Vec<Loader>,
    #[serde(default)]
    pub launcher: LauncherConfig,
    #[serde(default)]
    pub error_policy: ErrorPolicy,
    #[serde(default = "default_timeout_secs")]
    pub startup_timeout_secs: u64,
    #[serde(default)]
    pub server_properties: BTreeMap<String, String>,
    /// Optional fixture copies (`src_relative_to_suite -> dest_relative_to_sandbox`).
    #[serde(default)]
    pub fixtures: BTreeMap<String, String>,
}

impl SuiteConfig {
    pub fn load(suite_dir: &Path) -> Result<Self> {
        let cfg_path = suite_dir.join("config.yaml");
        let raw = std::fs::read_to_string(&cfg_path)
            .with_context(|| format!("Failed to read suite config {}", cfg_path.display()))?;
        let parsed: SuiteConfig = serde_yaml::from_str(&raw)
            .with_context(|| format!("Failed to parse YAML in {}", cfg_path.display()))?;
        Ok(parsed)
    }

    pub fn snapshots_dir(suite_dir: &Path, loader: Loader) -> PathBuf {
        suite_dir.join("snapshots").join(loader.to_string())
    }
}
