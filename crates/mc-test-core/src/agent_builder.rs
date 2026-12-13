use anyhow::{bail, Context, Result};
use mc_test_protocol::Loader;
use std::path::{Path, PathBuf};
use std::process::Command;
use tracing::info;

use crate::paths::{agent_cache_dir, agent_jar_path, find_agent_project_dir};

#[derive(Debug, Clone)]
pub struct BuiltAgentJars {
    pub fabric: PathBuf,
    pub neoforge: PathBuf,
}

/// Builds `agent/` Fabric & NeoForge jars using Gradle and caches them in
/// `~/.cache/mc-test/agents/<mc_version>/`.
pub fn build_and_cache_agent(
    mc_version: &str,
    agent_dir_override: Option<&Path>,
) -> Result<BuiltAgentJars> {
    let agent_dir = find_agent_project_dir(agent_dir_override).ok_or_else(|| {
        anyhow::anyhow!(
            "Could not locate mc-test `agent/` Gradle directory. Pass --agent-dir or set MC_TEST_AGENT_DIR."
        )
    })?;

    let gradlew = agent_dir.join("gradlew");
    if !gradlew.exists() {
        bail!("Gradle wrapper not found at {}", gradlew.display());
    }

    info!("Building mc-test-agent jars from {}", agent_dir.display());
    let status = Command::new(&gradlew)
        .current_dir(&agent_dir)
        .args([":fabric:jar", ":neoforge:jar", "--no-daemon"])
        .status()
        .with_context(|| format!("Failed to launch {}", gradlew.display()))?;

    if !status.success() {
        bail!("Building mc-test-agent failed with exit status {status}");
    }

    let fabric_built = find_built_jar(&agent_dir.join("fabric/build/libs"), "mc-test-agent-fabric")?;
    let neoforge_built =
        find_built_jar(&agent_dir.join("neoforge/build/libs"), "mc-test-agent-neoforge")?;

    let cache_dir = agent_cache_dir(mc_version);
    std::fs::create_dir_all(&cache_dir)
        .with_context(|| format!("Failed to create agent cache dir {}", cache_dir.display()))?;

    let fabric_dest = agent_jar_path(mc_version, Loader::Fabric);
    let neoforge_dest = agent_jar_path(mc_version, Loader::NeoForge);

    std::fs::copy(&fabric_built, &fabric_dest).with_context(|| {
        format!(
            "Failed to copy {} -> {}",
            fabric_built.display(),
            fabric_dest.display()
        )
    })?;
    std::fs::copy(&neoforge_built, &neoforge_dest).with_context(|| {
        format!(
            "Failed to copy {} -> {}",
            neoforge_built.display(),
            neoforge_dest.display()
        )
    })?;

    info!("Cached Fabric agent jar:   {}", fabric_dest.display());
    info!("Cached NeoForge agent jar: {}", neoforge_dest.display());

    Ok(BuiltAgentJars {
        fabric: fabric_dest,
        neoforge: neoforge_dest,
    })
}

/// Returns the cached agent jar path for `mc_version` + `loader`, building it on demand if absent.
pub fn ensure_agent_jar(
    mc_version: &str,
    loader: Loader,
    agent_dir_override: Option<&Path>,
) -> Result<PathBuf> {
    let dest = agent_jar_path(mc_version, loader);
    if dest.exists() {
        return Ok(dest);
    }
    info!(
        "Cached agent jar missing at {}; building agent automatically...",
        dest.display()
    );
    let built = build_and_cache_agent(mc_version, agent_dir_override)?;
    Ok(match loader {
        Loader::Fabric => built.fabric,
        Loader::NeoForge => built.neoforge,
    })
}

fn find_built_jar(libs_dir: &Path, prefix: &str) -> Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(libs_dir)
        .with_context(|| format!("Failed to read {}", libs_dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            name.starts_with(prefix)
                && name.ends_with(".jar")
                && !name.ends_with("-sources.jar")
                && !name.ends_with("-dev.jar")
                && !name.ends_with("-javadoc.jar")
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next().ok_or_else(|| {
        anyhow::anyhow!(
            "No jar starting with '{prefix}' found in {}",
            libs_dir.display()
        )
    })
}
