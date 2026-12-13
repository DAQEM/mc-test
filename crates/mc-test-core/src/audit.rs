use anyhow::Result;
use mc_test_protocol::{CapturedError, Loader, ModInfo, Role};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tracing::info;

use crate::display::{DisplayConfig, DisplaySession};
use crate::gradle_launcher::{launch_gradle_instance, GradleLaunchConfig};
use crate::sandbox::Sandbox;

#[derive(Debug, Clone)]
pub struct AuditOptions {
    pub repo_dir: PathBuf,
    pub mc_version: String,
    pub loaders: Vec<Loader>,
    pub sides: Vec<Role>,
    pub headed: bool,
    pub timeout: Duration,
    pub wait_ticks: u32,
    pub ignore_error_patterns: Vec<String>,
    pub agent_dir: Option<PathBuf>,
    pub echo_logs: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditTargetResult {
    pub loader: Loader,
    pub side: Role,
    pub passed: bool,
    pub duration_ms: u64,
    pub mixin_audit_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mixin_error: Option<String>,
    pub loaded_mods: Vec<ModInfo>,
    pub unexpected_errors: Vec<CapturedError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    pub repo: String,
    pub passed: bool,
    pub results: Vec<AuditTargetResult>,
}

/// Default benign Minecraft startup log errors (offline dev auth / RenderPearl fallback / first-run files)
/// that should not fail a clean boot audit.
pub const DEFAULT_IGNORE_PATTERNS: &[&str] = &[
    r"Failed to load properties from file: server\.properties",
    r"Failed to load white-list:",
    r"Failed to load operators list:",
    r"Failed to load user banlist:",
    r"Failed to load ip banlist:",
    r"Failed to fetch user properties",
    r"Failed to fetch Realms feature flags",
    r"Couldn't connect to realms",
    r"Failed to create backend OpenGL",
];

pub async fn run_audit(opts: &AuditOptions) -> Result<AuditReport> {
    let mut ignore_regexes: Vec<Regex> = DEFAULT_IGNORE_PATTERNS
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect();
    for pat in &opts.ignore_error_patterns {
        if let Ok(re) = Regex::new(pat) {
            ignore_regexes.push(re);
        }
    }

    let mut results = Vec::new();
    for &loader in &opts.loaders {
        for &side in &opts.sides {
            let res = audit_single(opts, loader, side, &ignore_regexes).await;
            results.push(res);
        }
    }

    let passed = results.iter().all(|r| r.passed);
    Ok(AuditReport {
        repo: opts.repo_dir.display().to_string(),
        passed,
        results,
    })
}

async fn audit_single(
    opts: &AuditOptions,
    loader: Loader,
    side: Role,
    ignore_regexes: &[Regex],
) -> AuditTargetResult {
    let started = Instant::now();
    info!("Auditing {loader} {side} in {}", opts.repo_dir.display());

    let sandbox = match Sandbox::new_temp(&format!("audit-{loader}-{side}")) {
        Ok(sb) => sb,
        Err(e) => {
            return AuditTargetResult {
                loader,
                side,
                passed: false,
                duration_ms: started.elapsed().as_millis() as u64,
                mixin_audit_ok: false,
                mixin_error: None,
                loaded_mods: vec![],
                unexpected_errors: vec![],
                failure_reason: Some(format!("Failed to create sandbox: {e}")),
            };
        }
    };

    let mut cfg = GradleLaunchConfig::new(opts.repo_dir.clone(), loader, side, &opts.mc_version);
    cfg.startup_timeout = opts.timeout;
    cfg.agent_dir = opts.agent_dir.clone();
    cfg.echo_logs = opts.echo_logs;
    let _display_session = if side == Role::Client {
        cfg.username = Some("audit_player".into());
        let dcfg = DisplayConfig {
            headed: opts.headed,
            ..DisplayConfig::default()
        };
        match DisplaySession::acquire(&dcfg) {
            Ok(session) => {
                cfg.extra_env.extend(session.env_vars().iter().cloned());
                Some(session)
            }
            Err(e) => {
                return AuditTargetResult {
                    loader,
                    side,
                    passed: false,
                    duration_ms: started.elapsed().as_millis() as u64,
                    mixin_audit_ok: false,
                    mixin_error: None,
                    loaded_mods: vec![],
                    unexpected_errors: vec![],
                    failure_reason: Some(format!("Display setup failed: {e}")),
                };
            }
        }
    } else {
        None
    };

    let instance = match launch_gradle_instance(&cfg, &sandbox, "audit").await {
        Ok(inst) => inst,
        Err(e) => {
            return AuditTargetResult {
                loader,
                side,
                passed: false,
                duration_ms: started.elapsed().as_millis() as u64,
                mixin_audit_ok: false,
                mixin_error: None,
                loaded_mods: vec![],
                unexpected_errors: vec![],
                failure_reason: Some(format!("Startup failed: {e}")),
            };
        }
    };

    let mut loaded_mods = Vec::new();
    let mut mixin_audit_ok = false;
    let mut mixin_error = None;
    let mut unexpected_errors = Vec::new();
    let mut failure_reason = None;

    match instance.rpc.hello().await {
        Ok(hello) => {
            loaded_mods = hello.mods;
        }
        Err(e) => {
            failure_reason = Some(format!("system.hello failed: {e}"));
        }
    }

    if failure_reason.is_none() {
        match instance.rpc.audit_mixins().await {
            Ok(audit) => {
                mixin_audit_ok = audit.ok;
                mixin_error = audit.error.clone();
                if !audit.ok {
                    failure_reason = Some(format!(
                        "Mixin audit failed: {}",
                        audit.error.unwrap_or_else(|| "unknown error".into())
                    ));
                }
            }
            Err(e) => {
                failure_reason = Some(format!("system.audit_mixins RPC failed: {e}"));
            }
        }
    }

    if failure_reason.is_none() && opts.wait_ticks > 0 {
        let tick_res = match side {
            Role::Server => instance
                .rpc
                .server_wait_ticks(opts.wait_ticks)
                .await
                .map(|_| ()),
            Role::Client => instance
                .rpc
                .client_wait_ticks(opts.wait_ticks)
                .await
                .map(|_| ()),
        };
        if let Err(e) = tick_res {
            failure_reason = Some(format!("wait_ticks({}) failed: {e}", opts.wait_ticks));
        }
    }

    if let Ok(drained) = instance.rpc.drain_errors(true).await {
        unexpected_errors = drained
            .errors
            .into_iter()
            .filter(|err| {
                !ignore_regexes
                    .iter()
                    .any(|re| re.is_match(&err.message) || re.is_match(&err.logger))
            })
            .collect();
        if !unexpected_errors.is_empty() && failure_reason.is_none() {
            failure_reason = Some(format!(
                "Captured {} unexpected ERROR/FATAL log(s): {}",
                unexpected_errors.len(),
                unexpected_errors[0].message
            ));
        }
    }

    let _ = instance.shutdown().await;

    let passed = failure_reason.is_none() && mixin_audit_ok && unexpected_errors.is_empty();
    AuditTargetResult {
        loader,
        side,
        passed,
        duration_ms: started.elapsed().as_millis() as u64,
        mixin_audit_ok,
        mixin_error,
        loaded_mods,
        unexpected_errors,
        failure_reason,
    }
}
