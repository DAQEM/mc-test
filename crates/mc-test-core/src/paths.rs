use mc_test_protocol::Loader;
use std::path::{Path, PathBuf};

/// Root cache directory for mc-test (`~/.cache/mc-test` on Linux, or `MC_TEST_CACHE_DIR` override).
pub fn cache_root() -> PathBuf {
    if let Ok(override_dir) = std::env::var("MC_TEST_CACHE_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from(".cache"))
        .join("mc-test")
}

/// Directory storing built mc-test-agent jars for a given Minecraft version.
pub fn agent_cache_dir(mc_version: &str) -> PathBuf {
    cache_root().join("agents").join(mc_version)
}

/// Path to the cached mc-test-agent jar for a specific MC version and loader.
pub fn agent_jar_path(mc_version: &str, loader: Loader) -> PathBuf {
    agent_cache_dir(mc_version).join(format!("mc-test-agent-{loader}.jar"))
}

/// Directory storing cached Minecraft + loader runtimes for `ProductionLauncher`.
pub fn runtime_cache_dir(mc_version: &str) -> PathBuf {
    cache_root().join("runtimes").join(mc_version)
}

/// Locate the `agent/` Gradle project directory relative to an explicit override, CWD, or binary location.
pub fn find_agent_project_dir(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        if dir.join("settings.gradle").exists() {
            return Some(dir.to_path_buf());
        }
    }
    if let Ok(env_dir) = std::env::var("MC_TEST_AGENT_DIR") {
        let p = PathBuf::from(env_dir);
        if p.join("settings.gradle").exists() {
            return Some(p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            let candidate = ancestor.join("agent");
            if candidate.join("settings.gradle").exists() {
                return Some(candidate);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            let candidate = ancestor.join("agent");
            if candidate.join("settings.gradle").exists() {
                return Some(candidate);
            }
        }
    }
    None
}
