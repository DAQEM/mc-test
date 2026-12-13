use mc_test_protocol::Loader;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::paths::{agent_jar_path, find_agent_project_dir};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckItem {
    pub name: String,
    pub status: CheckStatus,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorReport {
    pub mc_version: String,
    pub ok: bool,
    pub checks: Vec<CheckItem>,
}

pub fn run_doctor(mc_version: &str, agent_dir_override: Option<&Path>) -> DoctorReport {
    let mut checks = Vec::new();

    checks.push(check_java());
    checks.push(check_gradle(agent_dir_override));
    checks.push(check_display_and_xvfb());
    checks.push(check_mesa_lavapipe());
    checks.push(check_mesa_llvmpipe());
    checks.push(check_agent_jars(mc_version));

    let ok = checks.iter().all(|c| c.status != CheckStatus::Missing);
    DoctorReport {
        mc_version: mc_version.to_string(),
        ok,
        checks,
    }
}

fn check_java() -> CheckItem {
    let java_bin = std::env::var("JAVA_HOME")
        .ok()
        .map(|h| PathBuf::from(h).join("bin").join("java"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("java"));

    match Command::new(&java_bin).arg("-version").output() {
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stderr),
                String::from_utf8_lossy(&out.stdout)
            );
            let first_line = text.lines().next().unwrap_or("unknown").trim().to_string();
            let major = parse_java_major(&text);
            match major {
                Some(v) if v >= 25 => CheckItem {
                    name: "Java 25+".into(),
                    status: CheckStatus::Ok,
                    detail: format!("{first_line} (major {v})"),
                    hint: None,
                },
                Some(v) => CheckItem {
                    name: "Java 25+".into(),
                    status: CheckStatus::Missing,
                    detail: format!("Found Java {v} ({first_line}), Minecraft 26.x requires Java 25+"),
                    hint: Some("Install OpenJDK 25 (e.g. `sudo dnf install java-25-openjdk-devel` or Adoptium Temurin 25) and set JAVA_HOME.".into()),
                },
                None => CheckItem {
                    name: "Java 25+".into(),
                    status: CheckStatus::Warn,
                    detail: format!("Could not parse Java major version from: {first_line}"),
                    hint: Some("Verify `java -version` reports JDK 25+.".into()),
                },
            }
        }
        Err(err) => CheckItem {
            name: "Java 25+".into(),
            status: CheckStatus::Missing,
            detail: format!("Failed to execute java: {err}"),
            hint: Some("Install OpenJDK 25 and ensure `java` is on PATH or JAVA_HOME is set.".into()),
        },
    }
}

pub fn parse_java_major(output: &str) -> Option<u32> {
    for line in output.lines() {
        if let Some(start) = line.find('"') {
            if let Some(end) = line[start + 1..].find('"') {
                let ver = &line[start + 1..start + 1 + end];
                let first = ver.split('.').next()?;
                if let Ok(major) = first.parse::<u32>() {
                    return Some(major);
                }
            }
        }
    }
    None
}

fn check_gradle(agent_dir_override: Option<&Path>) -> CheckItem {
    let agent_dir = find_agent_project_dir(agent_dir_override);
    if let Some(dir) = &agent_dir {
        let gradlew = dir.join("gradlew");
        if gradlew.exists() {
            return CheckItem {
                name: "Gradle / Wrapper".into(),
                status: CheckStatus::Ok,
                detail: format!("Found wrapper at {}", gradlew.display()),
                hint: None,
            };
        }
    }
    match which_in_path("gradle") {
        Some(path) => CheckItem {
            name: "Gradle / Wrapper".into(),
            status: CheckStatus::Ok,
            detail: format!("System gradle found at {}", path.display()),
            hint: None,
        },
        None => CheckItem {
            name: "Gradle / Wrapper".into(),
            status: CheckStatus::Warn,
            detail: "No global `gradle` binary found (target repos provide their own `./gradlew`)".into(),
            hint: Some("Ensure `agent/gradlew` exists or install Gradle if building outside a wrapper.".into()),
        },
    }
}

fn check_display_and_xvfb() -> CheckItem {
    let xvfb = which_in_path("Xvfb");
    let display = std::env::var("DISPLAY").ok().filter(|v| !v.is_empty());
    let wayland = std::env::var("WAYLAND_DISPLAY").ok().filter(|v| !v.is_empty());

    match (xvfb, display, wayland) {
        (Some(p), d, w) => CheckItem {
            name: "Display / Xvfb".into(),
            status: CheckStatus::Ok,
            detail: format!(
                "Xvfb at {} (DISPLAY={}, WAYLAND_DISPLAY={})",
                p.display(),
                d.as_deref().unwrap_or("unset"),
                w.as_deref().unwrap_or("unset")
            ),
            hint: None,
        },
        (None, Some(d), w) => CheckItem {
            name: "Display / Xvfb".into(),
            status: CheckStatus::Warn,
            detail: format!(
                "Xvfb not installed; active desktop display available (DISPLAY={d}, WAYLAND_DISPLAY={}). Use `--headed` locally.",
                w.as_deref().unwrap_or("unset")
            ),
            hint: Some(
                "For headless client runs, install Xvfb: Fedora: `sudo dnf install xorg-x11-server-Xvfb` | Debian/Ubuntu: `sudo apt install xvfb`".into(),
            ),
        },
        (None, None, Some(w)) => CheckItem {
            name: "Display / Xvfb".into(),
            status: CheckStatus::Warn,
            detail: format!("Xvfb not installed; WAYLAND_DISPLAY={w} is active. Use `--headed` locally."),
            hint: Some(
                "For headless client runs, install Xvfb: Fedora: `sudo dnf install xorg-x11-server-Xvfb` | Debian/Ubuntu: `sudo apt install xvfb`".into(),
            ),
        },
        (None, None, None) => CheckItem {
            name: "Display / Xvfb".into(),
            status: CheckStatus::Warn,
            detail: "Neither Xvfb nor DISPLAY/WAYLAND_DISPLAY detected (server-only tests will still work)".into(),
            hint: Some(
                "Install Xvfb for headless client tests: Fedora: `sudo dnf install xorg-x11-server-Xvfb` | Debian/Ubuntu: `sudo apt install xvfb`".into(),
            ),
        },
    }
}

pub fn find_lavapipe_icd() -> Option<PathBuf> {
    let dirs = [
        "/usr/share/vulkan/icd.d",
        "/etc/vulkan/icd.d",
        "/usr/local/share/vulkan/icd.d",
    ];
    for dir in dirs {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("lvp_icd") && name.ends_with(".json") {
                    return Some(entry.path());
                }
            }
        }
    }
    None
}

fn check_mesa_lavapipe() -> CheckItem {
    match find_lavapipe_icd() {
        Some(path) => CheckItem {
            name: "Mesa Lavapipe (Vulkan SW)".into(),
            status: CheckStatus::Ok,
            detail: format!("Found ICD at {}", path.display()),
            hint: None,
        },
        None => CheckItem {
            name: "Mesa Lavapipe (Vulkan SW)".into(),
            status: CheckStatus::Warn,
            detail: "No lvp_icd*.json found in /usr/share/vulkan/icd.d".into(),
            hint: Some(
                "Install Mesa Vulkan drivers for headless Vulkan rendering: Fedora: `sudo dnf install mesa-vulkan-drivers` | Debian/Ubuntu: `sudo apt install mesa-vulkan-drivers`".into(),
            ),
        },
    }
}

fn check_mesa_llvmpipe() -> CheckItem {
    let candidates = [
        "/usr/lib64/dri/swrast_dri.so",
        "/usr/lib64/dri/libdril_dri.so",
        "/usr/lib/x86_64-linux-gnu/dri/swrast_dri.so",
        "/usr/lib/aarch64-linux-gnu/dri/swrast_dri.so",
        "/usr/lib/dri/swrast_dri.so",
        "/usr/lib64/libGLX_mesa.so.0",
        "/usr/lib/x86_64-linux-gnu/libGLX_mesa.so.0",
    ];
    for candidate in candidates {
        if Path::new(candidate).exists() {
            return CheckItem {
                name: "Mesa LLVMpipe (OpenGL SW)".into(),
                status: CheckStatus::Ok,
                detail: format!("Found Mesa software OpenGL library at {candidate}"),
                hint: None,
            };
        }
    }
    CheckItem {
        name: "Mesa LLVMpipe (OpenGL SW)".into(),
        status: CheckStatus::Warn,
        detail: "Could not locate Mesa swrast/libGLX_mesa in standard library directories".into(),
        hint: Some(
            "Install Mesa DRI drivers: Fedora: `sudo dnf install mesa-dri-drivers` | Debian/Ubuntu: `sudo apt install libgl1-mesa-dri`".into(),
        ),
    }
}

fn check_agent_jars(mc_version: &str) -> CheckItem {
    let fabric = agent_jar_path(mc_version, Loader::Fabric);
    let neoforge = agent_jar_path(mc_version, Loader::NeoForge);
    match (fabric.exists(), neoforge.exists()) {
        (true, true) => CheckItem {
            name: format!("Cached Agent Jars ({mc_version})"),
            status: CheckStatus::Ok,
            detail: format!("Both Fabric and NeoForge jars present in {}", fabric.parent().unwrap().display()),
            hint: None,
        },
        (f, n) => CheckItem {
            name: format!("Cached Agent Jars ({mc_version})"),
            status: CheckStatus::Warn,
            detail: format!("fabric={}, neoforge={}", if f { "ok" } else { "missing" }, if n { "ok" } else { "missing" }),
            hint: Some(format!("Run `mc-test build-agent --mc {mc_version}` to build and cache the agent jars.")),
        },
    }
}

pub fn which_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openjdk_25_version_string() {
        let sample = "openjdk version \"25.0.5\" 2026-10-20\nOpenJDK Runtime Environment (build 25.0.5+8)";
        assert_eq!(parse_java_major(sample), Some(25));
    }

    #[test]
    fn doctor_returns_structured_report() {
        let report = run_doctor("26.3", None);
        assert_eq!(report.mc_version, "26.3");
        assert!(report.checks.len() >= 5);
    }
}
