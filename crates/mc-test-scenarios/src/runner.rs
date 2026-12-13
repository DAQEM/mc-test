use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use glob::Pattern;
use mc_test_core::{
    assert_non_blank_image, build_http_client, compare_or_update_snapshot, compute_dssim,
    discover_target_mod_jars, resolve_mod_dependency, save_failure_bundle, write_json_report,
    write_junit_xml, CaseReport, DisplayConfig, GradleLaunchConfig, ProductionLaunchConfig,
    RunReport, ScenarioReport, TestCluster, DEFAULT_IGNORE_PATTERNS,
};
use mc_test_protocol::{CapturedError, Loader, Role};
use regex::Regex;
use rusqlite::{types::ValueRef, Connection};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tracing::{info, warn};

use crate::config::{LauncherMode, SuiteConfig};
use crate::expr::{eval_bool_expr, interpolate_value};
use crate::schema::{discover_scenarios, ScenarioSpec, StepSpec};

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub repo_dir: PathBuf,
    /// Optional override for suite directory (defaults to `<repo_dir>/mc-test`).
    pub suite_dir: Option<PathBuf>,
    pub loaders: Option<Vec<Loader>>,
    pub filter: Option<String>,
    pub headed: bool,
    pub update_snapshots: bool,
    pub junit_path: Option<PathBuf>,
    pub output_dir: PathBuf,
    pub agent_dir: Option<PathBuf>,
    pub echo_logs: bool,
    /// Optional override for launcher mode (`gradle_dev` vs `production`).
    pub mode_override: Option<LauncherMode>,
}

/// Optional callback allowing Milestone 5's `ProductionLauncher` to plug directly into the scenario runner
/// without circular crate dependencies.
pub type CustomClusterStarter = Box<
    dyn Fn(
            Loader,
            &SuiteConfig,
            &ScenarioSpec,
            &RunOptions,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<TestCluster>> + Send>>
        + Send
        + Sync,
>;

pub async fn run_suite(opts: &RunOptions) -> Result<RunReport> {
    run_suite_with_starter(opts, None).await
}

pub async fn run_suite_with_starter(
    opts: &RunOptions,
    production_starter: Option<&CustomClusterStarter>,
) -> Result<RunReport> {
    let started_at = Utc::now();
    let timer = Instant::now();

    let suite_dir = opts
        .suite_dir
        .clone()
        .unwrap_or_else(|| opts.repo_dir.join("mc-test"));
    let config = SuiteConfig::load(&suite_dir)?;
    let discovered = discover_scenarios(&suite_dir)?;
    if discovered.is_empty() {
        bail!("No scenario YAML files found in {}/scenarios", suite_dir.display());
    }

    let loaders = opts
        .loaders
        .clone()
        .unwrap_or_else(|| config.loaders.clone());
    let filter_pat = match &opts.filter {
        Some(f) => Some(Pattern::new(f).with_context(|| format!("Invalid filter glob '{f}'"))?),
        None => None,
    };

    let mut ignore_regexes: Vec<Regex> = DEFAULT_IGNORE_PATTERNS
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect();
    for pat in &config.error_policy.ignore_patterns {
        if let Ok(re) = Regex::new(pat) {
            ignore_regexes.push(re);
        }
    }

    std::fs::create_dir_all(&opts.output_dir)?;
    let abs_output_dir = opts
        .output_dir
        .canonicalize()
        .unwrap_or_else(|_| opts.output_dir.clone());
    let mut opts_resolved = opts.clone();
    opts_resolved.output_dir = abs_output_dir;
    let opts = &opts_resolved;

    let mut scenario_reports = Vec::new();
    for loader in loaders {
        for (_path, scen) in &discovered {
            let matching_cases: Vec<_> = scen
                .cases
                .iter()
                .filter(|c| match &filter_pat {
                    Some(pat) => {
                        pat.matches(&c.name)
                            || pat.matches(&scen.name)
                            || pat.matches(&format!("{}/{}", scen.name, c.name))
                    }
                    None => true,
                })
                .cloned()
                .collect();

            if matching_cases.is_empty() && filter_pat.is_some() {
                continue;
            }

            let report = run_single_scenario(
                loader,
                &config,
                scen,
                &matching_cases,
                &suite_dir,
                opts,
                &ignore_regexes,
                production_starter,
            )
            .await;
            scenario_reports.push(report);
        }
    }

    let report = RunReport::from_scenarios(
        opts.repo_dir.display().to_string(),
        config.mc_version.clone(),
        started_at,
        timer.elapsed().as_millis() as u64,
        scenario_reports,
    );

    let json_path = opts.output_dir.join("report.json");
    write_json_report(&report, &json_path)?;
    if let Some(junit_path) = &opts.junit_path {
        write_junit_xml(&report, junit_path)?;
    }

    Ok(report)
}

#[allow(clippy::too_many_arguments)]
async fn run_single_scenario(
    loader: Loader,
    config: &SuiteConfig,
    scen: &ScenarioSpec,
    cases: &[crate::schema::CaseSpec],
    suite_dir: &Path,
    opts: &RunOptions,
    ignore_regexes: &[Regex],
    production_starter: Option<&CustomClusterStarter>,
) -> ScenarioReport {
    let scen_timer = Instant::now();
    info!("Running scenario '{}' on {}", scen.name, loader);

    let mode = opts.mode_override.unwrap_or(config.launcher.mode);
    let mut cluster = match start_cluster(loader, mode, config, scen, suite_dir, opts, production_starter).await {
        Ok(c) => c,
        Err(e) => {
            return ScenarioReport {
                name: scen.name.clone(),
                loader,
                passed: false,
                duration_ms: scen_timer.elapsed().as_millis() as u64,
                setup_error: Some(format!("Cluster startup failed: {e}")),
                cases: vec![],
            };
        }
    };

    let mut ctx = ExecContext::new(
        loader,
        suite_dir.to_path_buf(),
        opts.output_dir.clone(),
        scen.name.clone(),
        opts.update_snapshots,
    );

    // Run setup steps
    for step in &scen.setup {
        if let Err(e) = execute_step(&mut cluster, &mut ctx, step).await {
            let logs = cluster.collect_logs();
            let _ = save_failure_bundle(&opts.output_dir, loader, &scen.name, "setup", &logs, &[], None);
            let _ = cluster.shutdown().await;
            return ScenarioReport {
                name: scen.name.clone(),
                loader,
                passed: false,
                duration_ms: scen_timer.elapsed().as_millis() as u64,
                setup_error: Some(format!("Step '{}' failed: {e}", step.action)),
                cases: vec![],
            };
        }
    }

    // Drain benign startup errors before test cases begin
    let _ = drain_all_errors(&cluster, ignore_regexes).await;

    let mut case_reports = Vec::new();
    for case in cases {
        let case_timer = Instant::now();
        info!("  -> case: {}", case.name);
        ctx.current_case = case.name.clone();
        ctx.case_screenshots.clear();

        let mut failure_reason = None;
        for step in &case.steps {
            if let Err(e) = execute_step(&mut cluster, &mut ctx, step).await {
                failure_reason = Some(format!("Step '{}' failed: {e}", step.action));
                break;
            }
        }

        let unexpected_errors = if config.error_policy.fail_on_log_error {
            drain_all_errors(&cluster, ignore_regexes).await
        } else {
            vec![]
        };

        if failure_reason.is_none() && !unexpected_errors.is_empty() {
            failure_reason = Some(format!(
                "Captured {} unexpected ERROR/FATAL log(s): {}",
                unexpected_errors.len(),
                unexpected_errors[0].message
            ));
        }

        let passed = failure_reason.is_none();
        let artifact_dir = if !passed {
            let logs = cluster.collect_logs();
            let last_screen = inspect_first_client_screen(&cluster).await;
            let saved = save_failure_bundle(
                &opts.output_dir,
                loader,
                &scen.name,
                &case.name,
                &logs,
                &unexpected_errors,
                last_screen.as_ref(),
            )
            .ok();
            // Also try capturing a failure screenshot from each active client
            if let Some(ref adir) = saved {
                for (cname, client) in &cluster.clients {
                    let fail_png = adir.join(format!("failure-{cname}.png"));
                    let _ = client
                        .instance
                        .rpc
                        .call_raw(
                            "client.screenshot",
                            json!({"path": fail_png.to_string_lossy()}),
                        )
                        .await;
                }
            }
            saved
        } else {
            None
        };

        case_reports.push(CaseReport {
            name: case.name.clone(),
            passed,
            duration_ms: case_timer.elapsed().as_millis() as u64,
            failure_reason,
            unexpected_errors,
            screenshots: ctx.case_screenshots.clone(),
            artifact_dir,
        });
    }

    // Best-effort teardown steps
    for step in &scen.teardown {
        if let Err(e) = execute_step(&mut cluster, &mut ctx, step).await {
            warn!("Teardown step '{}' failed: {e}", step.action);
        }
    }

    let _ = cluster.shutdown().await;

    let passed = case_reports.iter().all(|c| c.passed);
    ScenarioReport {
        name: scen.name.clone(),
        loader,
        passed,
        duration_ms: scen_timer.elapsed().as_millis() as u64,
        setup_error: None,
        cases: case_reports,
    }
}

async fn start_cluster(
    loader: Loader,
    mode: LauncherMode,
    config: &SuiteConfig,
    scen: &ScenarioSpec,
    suite_dir: &Path,
    opts: &RunOptions,
    production_starter: Option<&CustomClusterStarter>,
) -> Result<TestCluster> {
    if mode == LauncherMode::Production {
        if let Some(starter) = production_starter {
            let cluster = starter(loader, config, scen, opts).await?;
            for (src_rel, dst_rel) in &config.fixtures {
                cluster
                    .sandbox
                    .copy_fixture(&suite_dir.join(src_rel), Path::new(dst_rel))?;
            }
            return Ok(cluster);
        }
        return start_production_cluster(loader, config, scen, suite_dir, opts).await;
    }

    let mut cluster = TestCluster::new(loader, &format!("run-{}-{}", loader, scen.name))?;
    for (src_rel, dst_rel) in &config.fixtures {
        cluster
            .sandbox
            .copy_fixture(&suite_dir.join(src_rel), Path::new(dst_rel))?;
    }

    let subproject = match loader {
        Loader::Fabric => config.launcher.fabric_project.clone(),
        Loader::NeoForge => config.launcher.neoforge_project.clone(),
    };
    let timeout = Duration::from_secs(config.startup_timeout_secs);

    if scen.topology.server {
        let mut srv_cfg =
            GradleLaunchConfig::new(opts.repo_dir.clone(), loader, Role::Server, &config.mc_version);
        srv_cfg.subproject = subproject.clone();
        srv_cfg.startup_timeout = timeout;
        srv_cfg.agent_dir = opts.agent_dir.clone();
        srv_cfg.server_properties = config.server_properties.clone();
        srv_cfg.echo_logs = opts.echo_logs;
        cluster.start_gradle_server(srv_cfg).await?;
    }

    let dcfg = DisplayConfig {
        headed: opts.headed,
        backend: config.launcher.backend,
        ..DisplayConfig::default()
    };

    for client_name in &scen.topology.clients {
        let mut cli_cfg =
            GradleLaunchConfig::new(opts.repo_dir.clone(), loader, Role::Client, &config.mc_version);
        cli_cfg.subproject = subproject.clone();
        cli_cfg.startup_timeout = timeout;
        cli_cfg.agent_dir = opts.agent_dir.clone();
        cli_cfg.username = Some(client_name.clone());
        cli_cfg.echo_logs = opts.echo_logs;
        cluster
            .start_gradle_client(client_name.clone(), cli_cfg, &dcfg)
            .await?;
    }

    Ok(cluster)
}

async fn start_production_cluster(
    loader: Loader,
    config: &SuiteConfig,
    scen: &ScenarioSpec,
    suite_dir: &Path,
    opts: &RunOptions,
) -> Result<TestCluster> {
    let mut cluster = TestCluster::new(loader, &format!("prod-{}-{}", loader, scen.name))?;
    for (src_rel, dst_rel) in &config.fixtures {
        cluster
            .sandbox
            .copy_fixture(&suite_dir.join(src_rel), Path::new(dst_rel))?;
    }

    let explicit_jar = match loader {
        Loader::Fabric => config.launcher.fabric_jar.as_deref(),
        Loader::NeoForge => config.launcher.neoforge_jar.as_deref(),
    };
    let include_testmod = match loader {
        Loader::Fabric => config
            .launcher
            .fabric_project
            .as_deref()
            .map(|p| p.contains("testmod"))
            .unwrap_or(true),
        Loader::NeoForge => config
            .launcher
            .neoforge_project
            .as_deref()
            .map(|p| p.contains("testmod"))
            .unwrap_or(true),
    };

    let mut mod_jars =
        discover_target_mod_jars(&opts.repo_dir, loader, explicit_jar, include_testmod)?;

    let http = build_http_client()?;
    let mut dep_specs: Vec<String> = config.launcher.extra_mods.clone();
    if let Some(loader_specific) = config.launcher.loader_extra_mods.get(&loader) {
        dep_specs.extend(loader_specific.iter().cloned());
    }
    for spec in &dep_specs {
        let resolved =
            resolve_mod_dependency(&http, spec, &opts.repo_dir, &config.launcher.maven_repos)
                .await?;
        mod_jars.extend(resolved);
    }

    let repo_props = read_gradle_properties(&opts.repo_dir);
    let fabric_loader_version = config
        .launcher
        .fabric_loader_version
        .clone()
        .or_else(|| repo_props.get("fabric_loader_version").cloned());
    let neoforge_version = config
        .launcher
        .neoforge_version
        .clone()
        .or_else(|| repo_props.get("neoforge_version").cloned());

    let timeout = Duration::from_secs(config.startup_timeout_secs);

    if scen.topology.server {
        let mut srv_cfg = ProductionLaunchConfig::new(
            loader,
            Role::Server,
            &config.mc_version,
            mod_jars.clone(),
        );
        srv_cfg.fabric_loader_version = fabric_loader_version.clone();
        srv_cfg.neoforge_version = neoforge_version.clone();
        srv_cfg.agent_dir = opts.agent_dir.clone();
        srv_cfg.server_properties = config.server_properties.clone();
        srv_cfg.startup_timeout = timeout;
        srv_cfg.echo_logs = opts.echo_logs;
        cluster.start_production_server(srv_cfg).await?;
    }

    let dcfg = DisplayConfig {
        headed: opts.headed,
        backend: config.launcher.backend,
        ..DisplayConfig::default()
    };

    for client_name in &scen.topology.clients {
        let mut cli_cfg = ProductionLaunchConfig::new(
            loader,
            Role::Client,
            &config.mc_version,
            mod_jars.clone(),
        );
        cli_cfg.fabric_loader_version = fabric_loader_version.clone();
        cli_cfg.neoforge_version = neoforge_version.clone();
        cli_cfg.agent_dir = opts.agent_dir.clone();
        cli_cfg.username = Some(client_name.clone());
        cli_cfg.startup_timeout = timeout;
        cli_cfg.echo_logs = opts.echo_logs;
        cluster
            .start_production_client(client_name.clone(), cli_cfg, &dcfg)
            .await?;
    }

    Ok(cluster)
}

fn read_gradle_properties(repo_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(raw) = std::fs::read_to_string(repo_dir.join("gradle.properties")) {
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                map.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    map
}

struct ExecContext {
    loader: Loader,
    suite_dir: PathBuf,
    output_dir: PathBuf,
    scenario_name: String,
    current_case: String,
    update_snapshots: bool,
    vars: HashMap<String, Value>,
    screenshots: HashMap<String, PathBuf>,
    case_screenshots: Vec<PathBuf>,
}

impl ExecContext {
    fn new(
        loader: Loader,
        suite_dir: PathBuf,
        output_dir: PathBuf,
        scenario_name: String,
        update_snapshots: bool,
    ) -> Self {
        Self {
            loader,
            suite_dir,
            output_dir,
            scenario_name,
            current_case: "setup".into(),
            update_snapshots,
            vars: HashMap::new(),
            screenshots: HashMap::new(),
            case_screenshots: Vec::new(),
        }
    }
}

async fn execute_step(cluster: &mut TestCluster, ctx: &mut ExecContext, step: &StepSpec) -> Result<()> {
    let action = step.action.as_str();
    let params = interpolate_value(&step.params, &ctx.vars)?;

    match action {
        "assert" => {
            let expr = params
                .get("expr")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow!("assert step requires 'expr' string"))?;
            let ok = eval_bool_expr(expr, &ctx.vars)?;
            if !ok {
                let custom = params.get("message").and_then(|v| v.as_str());
                if let Some(m) = custom {
                    bail!("Assertion failed ({m}): `{expr}`");
                } else {
                    bail!("Assertion failed: `{expr}` (vars: {})", summarize_vars(&ctx.vars));
                }
            }
            Ok(())
        }
        "wait_until" => Box::pin(execute_wait_until(cluster, ctx, &params)).await,
        "server.restart" => {
            cluster.restart_server().await?;
            Ok(())
        }
        "fs.write" => execute_fs_write(cluster, &params),
        "fs.read" => execute_fs_read(cluster, ctx, &params),
        "fs.assert_exists" => execute_fs_assert_exists(cluster, &params),
        "sqlite.query" => execute_sqlite_query(cluster, ctx, &params),
        _ if action.starts_with("server.") => {
            let rpc_method = match action {
                "server.audit_mixins" => "system.audit_mixins",
                "server.hello" => "system.hello",
                "server.drain_errors" => "system.drain_errors",
                other => other,
            };
            let (save_as, clean_params) = extract_save_as(&params);
            let res = cluster.server_rpc()?.call_raw(rpc_method, clean_params).await?;
            if rpc_method == "system.audit_mixins" && res.get("ok") != Some(&Value::Bool(true)) {
                bail!("Server mixin audit failed: {res}");
            }
            if let Some(var) = save_as {
                ctx.vars.insert(var, res);
            }
            Ok(())
        }
        _ if action.starts_with("client.") => {
            execute_client_step(cluster, ctx, action, &params).await
        }
        _ if action.starts_with("ext.") => {
            let actor = params
                .get("actor")
                .and_then(|v| v.as_str())
                .unwrap_or("server");
            let (save_as, mut clean_params) = extract_save_as(&params);
            if let Some(obj) = clean_params.as_object_mut() {
                obj.remove("actor");
            }
            let rpc = resolve_actor_rpc(cluster, actor)?;
            let res = rpc.call_raw(action, clean_params).await?;
            if let Some(var) = save_as {
                ctx.vars.insert(var, res);
            }
            Ok(())
        }
        other => bail!("Unknown scenario step action '{other}'"),
    }
}

async fn execute_client_step(
    cluster: &TestCluster,
    ctx: &mut ExecContext,
    action: &str,
    params: &Value,
) -> Result<()> {
    // Format: client.<client_name>.<sub_method...>
    let rest = action.strip_prefix("client.").unwrap();
    let (client_name, sub) = rest
        .split_once('.')
        .ok_or_else(|| anyhow!("Invalid client step '{action}': expected client.<name>.<method>"))?;

    let rpc = cluster.client_rpc(client_name)?;
    let (save_as, mut clean_params) = extract_save_as(params);

    if sub == "screenshot" {
        return execute_screenshot_step(rpc, ctx, client_name, &clean_params, save_as).await;
    }

    let rpc_method = match sub {
        "audit_mixins" => "system.audit_mixins".to_string(),
        "hello" => "system.hello".to_string(),
        "drain_errors" => "system.drain_errors".to_string(),
        "connect" => {
            if let Some(obj) = clean_params.as_object_mut() {
                obj.entry("host".to_string())
                    .or_insert_with(|| Value::String("127.0.0.1".into()));
                if !obj.contains_key("port") {
                    let port = cluster.server_port().ok_or_else(|| {
                        anyhow!("client.{client_name}.connect omitted 'port' and no server is running")
                    })?;
                    obj.insert("port".into(), Value::from(port));
                }
            }
            "client.connect".to_string()
        }
        other => format!("client.{other}"),
    };

    let res = rpc.call_raw(&rpc_method, clean_params).await?;
    if rpc_method == "system.audit_mixins" && res.get("ok") != Some(&Value::Bool(true)) {
        bail!("Client '{client_name}' mixin audit failed: {res}");
    }
    if let Some(var) = save_as {
        ctx.vars.insert(var, res);
    }
    Ok(())
}

async fn execute_screenshot_step(
    rpc: &mc_test_core::RpcClient,
    ctx: &mut ExecContext,
    client_name: &str,
    params: &Value,
    save_as: Option<String>,
) -> Result<()> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("screenshot");
    let downscale = params.get("downscale").and_then(|v| v.as_i64()).unwrap_or(1);

    let shots_dir = ctx
        .output_dir
        .join("screenshots")
        .join(ctx.loader.to_string())
        .join(&ctx.scenario_name);
    std::fs::create_dir_all(&shots_dir)?;
    let actual_path = shots_dir.join(format!("{name}.png"));

    let res = rpc
        .call_raw(
            "client.screenshot",
            json!({
                "path": actual_path.to_string_lossy(),
                "downscale": downscale
            }),
        )
        .await?;

    assert_non_blank_image(&actual_path)?;
    ctx.screenshots.insert(name.to_string(), actual_path.clone());
    ctx.case_screenshots.push(actual_path.clone());

    if params.get("snapshot").and_then(|v| v.as_bool()).unwrap_or(false) {
        let max_dssim = params
            .get("max_dssim")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.01);
        let baseline = SuiteConfig::snapshots_dir(&ctx.suite_dir, ctx.loader)
            .join(format!("{name}.png"));
        let diff_dir = ctx
            .output_dir
            .join("diffs")
            .join(ctx.loader.to_string())
            .join(&ctx.scenario_name);

        let check = compare_or_update_snapshot(
            &actual_path,
            &baseline,
            &diff_dir,
            name,
            max_dssim,
            ctx.update_snapshots,
        )?;
        if !check.matched {
            bail!(
                "Visual regression on client.{client_name} screenshot '{name}': dssim={:.5} > max_dssim={:.5} (diff: {:?})",
                check.dssim_score,
                max_dssim,
                check.diff_path
            );
        }
    }

    if let Some(other_name) = params.get("must_differ_from").and_then(|v| v.as_str()) {
        let other_path = ctx.screenshots.get(other_name).ok_or_else(|| {
            anyhow!("must_differ_from references unknown earlier screenshot '{other_name}'")
        })?;
        let min_dssim = params
            .get("min_dssim")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0001);
        let score = compute_dssim(other_path, &actual_path)?;
        if score < min_dssim {
            bail!(
                "Screenshot '{name}' did not differ enough from '{other_name}': dssim={score:.6} < min_dssim={min_dssim:.6}"
            );
        }
    }

    if let Some(var) = save_as {
        ctx.vars.insert(var, res);
    }
    Ok(())
}

async fn execute_wait_until(
    cluster: &mut TestCluster,
    ctx: &mut ExecContext,
    params: &Value,
) -> Result<()> {
    let timeout_ticks = params
        .get("timeout_ticks")
        .and_then(|v| v.as_u64())
        .unwrap_or(40) as u32;
    let interval_ticks = params
        .get("interval_ticks")
        .and_then(|v| v.as_u64())
        .unwrap_or(2)
        .max(1) as u32;
    let expr = params
        .get("expr")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("wait_until requires 'expr'"))?;
    let call_step = params
        .get("call")
        .ok_or_else(|| anyhow!("wait_until requires 'call' step object"))?;
    let step: StepSpec = serde_json::from_value(call_step.clone())
        .context("Invalid 'call' step inside wait_until")?;
    let actor = params
        .get("actor")
        .and_then(|v| v.as_str())
        .unwrap_or("server");

    let mut elapsed = 0u32;
    loop {
        execute_step(cluster, ctx, &step).await?;
        if eval_bool_expr(expr, &ctx.vars)? {
            return Ok(());
        }
        if elapsed >= timeout_ticks {
            bail!(
                "wait_until timed out after {timeout_ticks} ticks: `{expr}` remained false (vars: {})",
                summarize_vars(&ctx.vars)
            );
        }
        if actor == "server" {
            cluster.server_rpc()?.server_wait_ticks(interval_ticks).await?;
        } else if let Some(cname) = actor.strip_prefix("client.") {
            cluster
                .client_rpc(cname)?
                .client_wait_ticks(interval_ticks)
                .await?;
        } else {
            bail!("Invalid wait_until actor '{actor}'");
        }
        elapsed += interval_ticks;
    }
}

fn resolve_scope_path(cluster: &TestCluster, params: &Value, key: &str) -> Result<PathBuf> {
    let rel = params
        .get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Missing required path param '{key}'"))?;
    let scope = params
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or("server");
    let base = if scope == "server" {
        cluster.server_dir()
    } else if scope == "sandbox" {
        cluster.sandbox.root().to_path_buf()
    } else if let Some(cname) = scope.strip_prefix("client.") {
        cluster.client_dir(cname)
    } else {
        bail!("Unknown fs/sqlite scope '{scope}' (expected server|sandbox|client.<name>)");
    };
    Ok(base.join(rel))
}

fn execute_fs_write(cluster: &TestCluster, params: &Value) -> Result<()> {
    let path = resolve_scope_path(cluster, params, "path")?;
    let content = params
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("fs.write requires 'content' string"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, content)
        .with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(())
}

fn execute_fs_read(cluster: &TestCluster, ctx: &mut ExecContext, params: &Value) -> Result<()> {
    let path = resolve_scope_path(cluster, params, "path")?;
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    if let Some(var) = params.get("save_as").and_then(|v| v.as_str()) {
        ctx.vars.insert(
            var.to_string(),
            json!({
                "path": path.to_string_lossy(),
                "content": content,
                "len": content.len(),
            }),
        );
    }
    Ok(())
}

fn execute_fs_assert_exists(cluster: &TestCluster, params: &Value) -> Result<()> {
    let path = resolve_scope_path(cluster, params, "path")?;
    let expected = params
        .get("exists")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let actual = path.exists();
    if actual != expected {
        bail!(
            "fs.assert_exists failed for {}: expected exists={expected}, got {actual}",
            path.display()
        );
    }
    Ok(())
}

fn execute_sqlite_query(cluster: &TestCluster, ctx: &mut ExecContext, params: &Value) -> Result<()> {
    let db_path = resolve_scope_path(cluster, params, "db")?;
    let sql = params
        .get("sql")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("sqlite.query requires 'sql' string"))?;
    let conn = Connection::open(&db_path)
        .with_context(|| format!("Failed to open SQLite database {}", db_path.display()))?;
    let mut stmt = conn
        .prepare(sql)
        .with_context(|| format!("Failed to prepare SQL: {sql}"))?;

    let col_names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows_out = Vec::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let mut obj = Map::new();
        for (i, name) in col_names.iter().enumerate() {
            let val = match row.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => Value::from(n),
                ValueRef::Real(f) => serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or(Value::Null),
                ValueRef::Text(bytes) => Value::String(String::from_utf8_lossy(bytes).to_string()),
                ValueRef::Blob(bytes) => Value::String(hex::encode(bytes)),
            };
            obj.insert(name.clone(), val);
        }
        rows_out.push(Value::Object(obj));
    }

    let result = json!({
        "row_count": rows_out.len(),
        "rows": rows_out,
    });
    if let Some(var) = params.get("save_as").and_then(|v| v.as_str()) {
        ctx.vars.insert(var.to_string(), result);
    }
    Ok(())
}

fn resolve_actor_rpc<'a>(cluster: &'a TestCluster, actor: &str) -> Result<&'a mc_test_core::RpcClient> {
    if actor == "server" {
        cluster.server_rpc()
    } else if let Some(cname) = actor.strip_prefix("client.") {
        cluster.client_rpc(cname)
    } else {
        bail!("Unknown actor '{actor}' (expected 'server' or 'client.<name>')")
    }
}

fn extract_save_as(params: &Value) -> (Option<String>, Value) {
    if let Some(obj) = params.as_object() {
        let mut cloned = obj.clone();
        let save_as = cloned
            .remove("save_as")
            .and_then(|v| v.as_str().map(|s| s.to_string()));
        (save_as, Value::Object(cloned))
    } else {
        (None, json!({}))
    }
}

async fn drain_all_errors(cluster: &TestCluster, ignore_regexes: &[Regex]) -> Vec<CapturedError> {
    let mut out = Vec::new();
    if let Some(srv) = &cluster.server {
        if let Ok(drained) = srv.rpc.drain_errors(true).await {
            out.extend(filter_errors(drained.errors, ignore_regexes));
        }
    }
    for c in cluster.clients.values() {
        if let Ok(drained) = c.instance.rpc.drain_errors(true).await {
            out.extend(filter_errors(drained.errors, ignore_regexes));
        }
    }
    out
}

fn filter_errors(errors: Vec<CapturedError>, ignore_regexes: &[Regex]) -> Vec<CapturedError> {
    errors
        .into_iter()
        .filter(|err| {
            !ignore_regexes
                .iter()
                .any(|re| re.is_match(&err.message) || re.is_match(&err.logger))
        })
        .collect()
}

async fn inspect_first_client_screen(cluster: &TestCluster) -> Option<Value> {
    let first = cluster.clients.values().next()?;
    first
        .instance
        .rpc
        .call_raw("client.screen.inspect", json!({}))
        .await
        .ok()
}

fn summarize_vars(vars: &HashMap<String, Value>) -> String {
    let mut keys: Vec<_> = vars.keys().collect();
    keys.sort();
    keys.into_iter()
        .map(|k| {
            let s = vars[k].to_string();
            let short = if s.len() > 240 {
                format!("{}...", &s[..240])
            } else {
                s
            };
            format!("{k}={short}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}
