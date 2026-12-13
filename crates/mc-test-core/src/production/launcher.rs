use anyhow::{anyhow, bail, Context, Result};
use mc_test_protocol::{Loader, Role};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::time::Duration;
use tracing::{debug, info};

use crate::agent_builder::ensure_agent_jar;
use crate::gradle_launcher::RunningInstance;
use crate::paths::runtime_cache_dir;
use crate::process::ManagedProcess;
use crate::production::deps::MavenCoord;
use crate::production::mojang::{
    download_verified, ensure_vanilla_client_runtime, ensure_version_json, offline_player_uuid,
    rules_allow_linux, shared_libraries_dir, substitute_args,
};
use crate::rpc_client::RpcClient;
use crate::sandbox::{allocate_free_port, generate_rpc_token, Sandbox};

const FABRIC_META_BASE: &str = "https://meta.fabricmc.net/v2";
const NEOFORGE_MAVEN_BASE: &str = "https://maven.neoforged.net/releases";
const NEOFORGE_VERSIONS_API: &str =
    "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge";

#[derive(Debug, Clone)]
pub struct ProductionLaunchConfig {
    pub loader: Loader,
    pub role: Role,
    pub mc_version: String,
    pub mod_jars: Vec<PathBuf>,
    pub fabric_loader_version: Option<String>,
    pub neoforge_version: Option<String>,
    pub agent_dir: Option<PathBuf>,
    pub extra_jvm_args: Vec<String>,
    pub extra_env: Vec<(String, String)>,
    pub username: Option<String>,
    pub server_game_port: Option<u16>,
    pub server_properties: BTreeMap<String, String>,
    pub startup_timeout: Duration,
    pub echo_logs: bool,
}

impl ProductionLaunchConfig {
    pub fn new(loader: Loader, role: Role, mc_version: impl Into<String>, mod_jars: Vec<PathBuf>) -> Self {
        Self {
            loader,
            role,
            mc_version: mc_version.into(),
            mod_jars,
            fabric_loader_version: None,
            neoforge_version: None,
            agent_dir: None,
            extra_jvm_args: Vec::new(),
            extra_env: Vec::new(),
            username: None,
            server_game_port: None,
            server_properties: BTreeMap::new(),
            startup_timeout: Duration::from_secs(180),
            echo_logs: false,
        }
    }
}

pub fn build_http_client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent("mc-test/0.1.0 (https://github.com/DAQEM/mc-test)")
        .build()?)
}

/// Launches a real Minecraft server or client using cached Fabric/NeoForge production runtimes
/// and staged built mod jars (zero Gradle invocation!).
pub async fn launch_production_instance(
    config: &ProductionLaunchConfig,
    sandbox: &Sandbox,
    instance_name: &str,
) -> Result<RunningInstance> {
    let http = build_http_client()?;
    let agent_jar = ensure_agent_jar(&config.mc_version, config.loader, config.agent_dir.as_deref())?;
    let rpc_port = allocate_free_port()?;
    let rpc_token = generate_rpc_token();

    let (run_dir, game_port) = match config.role {
        Role::Server => {
            let gp = match config.server_game_port {
                Some(p) => p,
                None => allocate_free_port()?,
            };
            let dir = sandbox.prepare_server(gp, &config.server_properties)?;
            (dir, Some(gp))
        }
        Role::Client => {
            let dir = sandbox.prepare_client(instance_name)?;
            (dir, None)
        }
    };

    // Stage mc-test-agent + all mod & dependency jars into <run_dir>/mods/
    let mods_dir = run_dir.join("mods");
    stage_mod_jars(&mods_dir, &agent_jar, &config.mod_jars)?;

    let java_bin = find_java_bin();
    let args = match (config.loader, config.role) {
        (Loader::Fabric, Role::Server) => {
            prepare_fabric_server_args(&http, config, &run_dir, rpc_port, &rpc_token).await?
        }
        (Loader::Fabric, Role::Client) => {
            prepare_fabric_client_args(&http, config, &run_dir, instance_name, rpc_port, &rpc_token)
                .await?
        }
        (Loader::NeoForge, Role::Server) => {
            prepare_neoforge_server_args(&http, &java_bin, config, &run_dir, rpc_port, &rpc_token)
                .await?
        }
        (Loader::NeoForge, Role::Client) => {
            prepare_neoforge_client_args(
                &http,
                &java_bin,
                config,
                &run_dir,
                instance_name,
                rpc_port,
                &rpc_token,
            )
            .await?
        }
    };

    info!(
        "Launching production {} {} ({} staged mod jars) in {}",
        config.loader,
        config.role,
        config.mod_jars.len() + 1,
        run_dir.display()
    );

    let label = format!("prod-{}-{}-{}", config.loader, config.role, instance_name);
    let mut process = ManagedProcess::spawn(
        label,
        &java_bin,
        &args,
        &run_dir,
        &config.extra_env,
        config.echo_logs,
    )?;

    let ready = process.wait_until_ready(config.startup_timeout).await?;
    let rpc = RpcClient::connect(ready.port, &rpc_token).await?;

    Ok(RunningInstance {
        role: config.role,
        loader: config.loader,
        rpc_port: ready.port,
        rpc_token,
        game_port,
        ready,
        rpc,
        process,
    })
}

fn find_java_bin() -> PathBuf {
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let p = PathBuf::from(home).join("bin").join("java");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("java")
}

fn stage_mod_jars(mods_dir: &Path, agent_jar: &Path, mod_jars: &[PathBuf]) -> Result<()> {
    if mods_dir.exists() {
        std::fs::remove_dir_all(mods_dir)?;
    }
    std::fs::create_dir_all(mods_dir)?;

    let mut seen_names = HashSet::new();
    for jar in std::iter::once(agent_jar).chain(mod_jars.iter().map(|p| p.as_path())) {
        let fname = jar
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| anyhow!("Invalid jar path: {}", jar.display()))?;
        if !seen_names.insert(fname.to_string()) {
            continue;
        }
        let dest = mods_dir.join(fname);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(jar.canonicalize().unwrap_or_else(|_| jar.to_path_buf()), &dest)
                .or_else(|_| std::fs::copy(jar, &dest).map(|_| ()))?;
        }
        #[cfg(not(unix))]
        {
            std::fs::copy(jar, &dest)?;
        }
    }
    Ok(())
}

// ============================================================
// FABRIC PRODUCTION RUNTIME
// ============================================================

#[derive(Deserialize)]
struct FabricLoaderListEntry {
    loader: FabricVersionObj,
}

#[derive(Deserialize)]
struct FabricVersionObj {
    version: String,
    stable: bool,
}

async fn resolve_fabric_loader_version(
    http: &Client,
    mc_version: &str,
    requested: Option<&str>,
) -> Result<String> {
    if let Some(v) = requested {
        return Ok(v.to_string());
    }
    let url = format!("{FABRIC_META_BASE}/versions/loader/{mc_version}");
    let entries: Vec<FabricLoaderListEntry> = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    entries
        .iter()
        .find(|e| e.loader.stable)
        .or_else(|| entries.first())
        .map(|e| e.loader.version.clone())
        .ok_or_else(|| anyhow!("No Fabric Loader version found for Minecraft {mc_version}"))
}

async fn resolve_fabric_installer_version(http: &Client) -> Result<String> {
    let url = format!("{FABRIC_META_BASE}/versions/installer");
    let entries: Vec<FabricVersionObj> = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    entries
        .iter()
        .find(|e| e.stable)
        .or_else(|| entries.first())
        .map(|e| e.version.clone())
        .ok_or_else(|| anyhow!("No Fabric Installer version found"))
}

async fn ensure_vanilla_server_jar(http: &Client, mc_version: &str) -> Result<PathBuf> {
    let version_json = ensure_version_json(http, mc_version).await?;
    let srv_dl = version_json
        .pointer("/downloads/server")
        .ok_or_else(|| anyhow!("Missing downloads.server in {mc_version}.json"))?;
    let url = srv_dl["url"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing server jar url"))?;
    let sha1 = srv_dl["sha1"].as_str();
    let dest = runtime_cache_dir(mc_version)
        .join("mojang")
        .join(format!("server-{mc_version}.jar"));
    download_verified(http, url, &dest, sha1).await?;
    Ok(dest)
}

async fn prepare_fabric_server_args(
    http: &Client,
    config: &ProductionLaunchConfig,
    run_dir: &Path,
    rpc_port: u16,
    rpc_token: &str,
) -> Result<Vec<String>> {
    let loader_ver = resolve_fabric_loader_version(
        http,
        &config.mc_version,
        config.fabric_loader_version.as_deref(),
    )
    .await?;
    let installer_ver = resolve_fabric_installer_version(http).await?;
    let vanilla_server_jar = ensure_vanilla_server_jar(http, &config.mc_version).await?;

    let launcher_jar = runtime_cache_dir(&config.mc_version)
        .join("fabric")
        .join(&loader_ver)
        .join("fabric-server-launch.jar");

    if !launcher_jar.is_file() {
        let url = format!(
            "{FABRIC_META_BASE}/versions/loader/{}/{loader_ver}/{installer_ver}/server/jar",
            config.mc_version
        );
        info!("Downloading Fabric server launcher jar for MC {} (loader {loader_ver})...", config.mc_version);
        download_verified(http, &url, &launcher_jar, None).await?;
    }

    // Point Fabric server launcher directly at cached vanilla server jar (avoids re-downloading)
    std::fs::write(
        run_dir.join("fabric-server-launcher.properties"),
        format!("serverJar={}\n", vanilla_server_jar.display()),
    )?;

    let mut args = vec![
        "-Xmx2G".to_string(),
        format!("-Dmc.test.rpc.port={rpc_port}"),
        format!("-Dmc.test.rpc.token={rpc_token}"),
        "-Dmc.test.role=server".to_string(),
    ];
    args.extend(config.extra_jvm_args.iter().cloned());
    args.push("-jar".to_string());
    args.push(launcher_jar.to_string_lossy().to_string());
    args.push("nogui".to_string());
    Ok(args)
}

async fn prepare_fabric_client_args(
    http: &Client,
    config: &ProductionLaunchConfig,
    run_dir: &Path,
    instance_name: &str,
    rpc_port: u16,
    rpc_token: &str,
) -> Result<Vec<String>> {
    let vanilla = ensure_vanilla_client_runtime(http, &config.mc_version).await?;
    let loader_ver = resolve_fabric_loader_version(
        http,
        &config.mc_version,
        config.fabric_loader_version.as_deref(),
    )
    .await?;

    let fabric_dir = runtime_cache_dir(&config.mc_version)
        .join("fabric")
        .join(&loader_ver);
    std::fs::create_dir_all(&fabric_dir)?;
    let profile_path = fabric_dir.join("profile.json");
    if !profile_path.is_file() {
        let url = format!(
            "{FABRIC_META_BASE}/versions/loader/{}/{loader_ver}/profile/json",
            config.mc_version
        );
        let raw = http.get(&url).send().await?.error_for_status()?.text().await?;
        std::fs::write(&profile_path, raw)?;
    }
    let profile: Value = serde_json::from_str(&std::fs::read_to_string(&profile_path)?)?;

    let libs_dir = shared_libraries_dir();
    let mut fabric_libs = Vec::new();
    if let Some(arr) = profile["libraries"].as_array() {
        for lib in arr {
            let Some(name) = lib["name"].as_str() else {
                continue;
            };
            let Some(coord) = MavenCoord::parse(name) else {
                continue;
            };
            let rel = coord.relative_path();
            let dest = libs_dir.join(&rel);
            let base = lib["url"]
                .as_str()
                .unwrap_or("https://maven.fabricmc.net/")
                .trim_end_matches('/');
            let url = format!("{base}/{rel}");
            download_verified(http, &url, &dest, None).await?;
            fabric_libs.push(dest);
        }
    }

    // Deduplicate classpath keeping Fabric libraries before vanilla libraries (so newer ASM/Mixin wins)
    let mut cp_entries: Vec<PathBuf> = Vec::new();
    let mut seen_ga = HashSet::new();
    for p in fabric_libs.into_iter().chain(vanilla.libraries.into_iter()) {
        if let Some(ga) = library_group_artifact_key(&libs_dir, &p) {
            if !seen_ga.insert(ga) {
                continue;
            }
        }
        cp_entries.push(p);
    }
    cp_entries.push(vanilla.client_jar.clone());

    let cp = cp_entries
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(":");

    let main_class = profile["mainClass"]
        .as_str()
        .unwrap_or("net.fabricmc.loader.impl.launch.knot.KnotClient")
        .to_string();

    let username = config
        .username
        .clone()
        .unwrap_or_else(|| instance_name.to_string());
    let uuid = offline_player_uuid(&username);

    let mut args = vec![
        "-Xmx2G".to_string(),
        format!("-Djava.library.path={}", vanilla.natives_dir.display()),
        format!("-Dmc.test.rpc.port={rpc_port}"),
        format!("-Dmc.test.rpc.token={rpc_token}"),
        "-Dmc.test.role=client".to_string(),
    ];
    args.extend(config.extra_jvm_args.iter().cloned());
    args.extend([
        "-cp".to_string(),
        cp,
        main_class,
        "--version".to_string(),
        config.mc_version.clone(),
        "--gameDir".to_string(),
        run_dir.to_string_lossy().to_string(),
        "--assetsDir".to_string(),
        vanilla.assets_dir.to_string_lossy().to_string(),
        "--assetIndex".to_string(),
        vanilla.asset_index_id,
        "--username".to_string(),
        username,
        "--uuid".to_string(),
        uuid,
        "--accessToken".to_string(),
        "0".to_string(),
        "--userType".to_string(),
        "legacy".to_string(),
        "--versionType".to_string(),
        "release".to_string(),
    ]);

    Ok(args)
}

// ============================================================
// NEOFORGE PRODUCTION RUNTIME
// ============================================================

#[derive(Deserialize)]
struct NeoForgeVersionsResp {
    versions: Vec<String>,
}

async fn resolve_neoforge_version(
    http: &Client,
    mc_version: &str,
    requested: Option<&str>,
) -> Result<String> {
    if let Some(v) = requested {
        return Ok(v.to_string());
    }
    let resp: NeoForgeVersionsResp = http
        .get(NEOFORGE_VERSIONS_API)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    // MC 26.3 -> NeoForge 26.3.x
    let prefix = format!("{mc_version}.");
    resp.versions
        .into_iter()
        .rev()
        .find(|v| v.starts_with(&prefix))
        .ok_or_else(|| anyhow!("No NeoForge version found starting with '{prefix}'"))
}

async fn ensure_neoforge_installer(
    http: &Client,
    mc_version: &str,
    nf_version: &str,
) -> Result<PathBuf> {
    let dir = runtime_cache_dir(mc_version).join("neoforge").join(nf_version);
    std::fs::create_dir_all(&dir)?;
    let installer = dir.join(format!("neoforge-{nf_version}-installer.jar"));
    if !installer.is_file() {
        let url = format!(
            "{NEOFORGE_MAVEN_BASE}/net/neoforged/neoforge/{nf_version}/neoforge-{nf_version}-installer.jar"
        );
        info!("Downloading NeoForge {nf_version} installer...");
        download_verified(http, &url, &installer, None).await?;
    }
    Ok(installer)
}

async fn prepare_neoforge_server_args(
    http: &Client,
    java_bin: &Path,
    config: &ProductionLaunchConfig,
    run_dir: &Path,
    rpc_port: u16,
    rpc_token: &str,
) -> Result<Vec<String>> {
    let nf_ver = resolve_neoforge_version(
        http,
        &config.mc_version,
        config.neoforge_version.as_deref(),
    )
    .await?;
    let installer = ensure_neoforge_installer(http, &config.mc_version, &nf_ver).await?;

    let srv_cache = runtime_cache_dir(&config.mc_version)
        .join("neoforge")
        .join(&nf_ver)
        .join("server");
    let unix_args_rel = format!("libraries/net/neoforged/neoforge/{nf_ver}/unix_args.txt");
    let unix_args_cached = srv_cache.join(&unix_args_rel);

    if !unix_args_cached.is_file() {
        std::fs::create_dir_all(&srv_cache)?;
        info!("Installing cached NeoForge {nf_ver} server runtime (one-time setup)...");
        let status = StdCommand::new(java_bin)
            .current_dir(&srv_cache)
            .args([
                "-jar",
                &installer.to_string_lossy(),
                "--installServer",
                &srv_cache.to_string_lossy(),
            ])
            .status()
            .context("Failed to execute NeoForge installer --installServer")?;
        if !status.success() || !unix_args_cached.is_file() {
            bail!(
                "NeoForge --installServer failed (status={status}, unix_args exists={})",
                unix_args_cached.is_file()
            );
        }
    }

    // Symlink cached `libraries/` into sandbox server dir so `@libraries/.../unix_args.txt` works cleanly
    let sandbox_libs = run_dir.join("libraries");
    if !sandbox_libs.exists() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(srv_cache.join("libraries"), &sandbox_libs)?;
    }

    let mut args = vec![
        "-Xmx2G".to_string(),
        format!("-Dmc.test.rpc.port={rpc_port}"),
        format!("-Dmc.test.rpc.token={rpc_token}"),
        "-Dmc.test.role=server".to_string(),
    ];
    args.extend(config.extra_jvm_args.iter().cloned());
    args.push(format!("@{unix_args_rel}"));
    args.push("nogui".to_string());
    Ok(args)
}

async fn prepare_neoforge_client_args(
    http: &Client,
    java_bin: &Path,
    config: &ProductionLaunchConfig,
    run_dir: &Path,
    instance_name: &str,
    rpc_port: u16,
    rpc_token: &str,
) -> Result<Vec<String>> {
    let vanilla = ensure_vanilla_client_runtime(http, &config.mc_version).await?;
    let nf_ver = resolve_neoforge_version(
        http,
        &config.mc_version,
        config.neoforge_version.as_deref(),
    )
    .await?;
    let installer = ensure_neoforge_installer(http, &config.mc_version, &nf_ver).await?;

    let cli_cache = runtime_cache_dir(&config.mc_version)
        .join("neoforge")
        .join(&nf_ver)
        .join("client");
    let version_name = format!("neoforge-{nf_ver}");
    let nf_json_path = cli_cache
        .join("versions")
        .join(&version_name)
        .join(format!("{version_name}.json"));

    if !nf_json_path.is_file() {
        std::fs::create_dir_all(&cli_cache)?;
        // Minimal launcher_profiles.json required by NeoForge client installer
        let profiles = cli_cache.join("launcher_profiles.json");
        if !profiles.exists() {
            std::fs::write(&profiles, r#"{"profiles":{}}"#)?;
        }
        info!("Installing cached NeoForge {nf_ver} client runtime (one-time setup)...");
        let status = StdCommand::new(java_bin)
            .current_dir(&cli_cache)
            .args([
                "-jar",
                &installer.to_string_lossy(),
                "--installClient",
                &cli_cache.to_string_lossy(),
            ])
            .status()
            .context("Failed to execute NeoForge installer --installClient")?;
        if !status.success() || !nf_json_path.is_file() {
            bail!(
                "NeoForge --installClient failed (status={status}, version json exists={})",
                nf_json_path.is_file()
            );
        }
    }

    let nf_json: Value = serde_json::from_str(&std::fs::read_to_string(&nf_json_path)?)?;
    let nf_libs_dir = cli_cache.join("libraries");
    let vanilla_libs_dir = shared_libraries_dir();

    // Ensure every vanilla library is also reachable under nf_libs_dir (via symlink) so `${library_directory}` resolves everything
    let mut cp_entries: Vec<PathBuf> = Vec::new();
    let mut seen_paths = HashSet::new();

    if let Some(nf_libs) = nf_json["libraries"].as_array() {
        for lib in nf_libs {
            if !rules_allow_linux(lib.get("rules")) {
                continue;
            }
            if let Some(rel) = lib.pointer("/downloads/artifact/path").and_then(|v| v.as_str()) {
                let p = nf_libs_dir.join(rel);
                if p.is_file() && seen_paths.insert(p.clone()) {
                    cp_entries.push(p);
                }
            }
        }
    }

    for vlib in &vanilla.libraries {
        if let Ok(rel) = vlib.strip_prefix(&vanilla_libs_dir) {
            let mirror = nf_libs_dir.join(rel);
            if !mirror.exists() {
                if let Some(parent) = mirror.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(vlib, &mirror);
            }
            if seen_paths.insert(mirror.clone()) {
                cp_entries.push(mirror);
            }
        } else if seen_paths.insert(vlib.clone()) {
            cp_entries.push(vlib.clone());
        }
    }

    let cp = cp_entries
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(":");

    let username = config
        .username
        .clone()
        .unwrap_or_else(|| instance_name.to_string());
    let uuid = offline_player_uuid(&username);

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("library_directory", nf_libs_dir.to_string_lossy().to_string());
    vars.insert("classpath_separator", ":".to_string());
    vars.insert("version_name", version_name.clone());
    vars.insert("natives_directory", vanilla.natives_dir.to_string_lossy().to_string());
    vars.insert("launcher_name", "mc-test".to_string());
    vars.insert("launcher_version", "0.1.0".to_string());
    vars.insert("classpath", cp.clone());
    vars.insert("auth_player_name", username.clone());
    vars.insert("game_directory", run_dir.to_string_lossy().to_string());
    vars.insert("assets_root", vanilla.assets_dir.to_string_lossy().to_string());
    vars.insert("assets_index_name", vanilla.asset_index_id.clone());
    vars.insert("auth_uuid", uuid.clone());
    vars.insert("auth_access_token", "0".to_string());
    vars.insert("clientid", "mc-test".to_string());
    vars.insert("auth_xuid", "0".to_string());
    vars.insert("user_type", "legacy".to_string());
    vars.insert("version_type", "release".to_string());

    let mut args = vec![
        "-Xmx2G".to_string(),
        format!("-Djava.library.path={}", vanilla.natives_dir.display()),
        format!("-Dmc.test.rpc.port={rpc_port}"),
        format!("-Dmc.test.rpc.token={rpc_token}"),
        "-Dmc.test.role=client".to_string(),
    ];
    args.extend(config.extra_jvm_args.iter().cloned());

    // Add NeoForge JVM args (module-path, --add-opens, --add-exports, etc.)
    collect_version_args(nf_json.pointer("/arguments/jvm"), &vars, &mut args);
    // Ensure -cp is included if not already added by jvm args
    if !args.iter().any(|a| a == "-cp" || a == "-classpath") {
        args.push("-cp".to_string());
        args.push(cp);
    }

    let main_class = nf_json["mainClass"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing mainClass in {}", nf_json_path.display()))?
        .to_string();
    args.push(main_class);

    // Add vanilla game args first, then NeoForge game args (--fml.neoForgeVersion, --launchTarget, etc.)
    collect_version_args(vanilla.version_json.pointer("/arguments/game"), &vars, &mut args);
    collect_version_args(nf_json.pointer("/arguments/game"), &vars, &mut args);

    debug!("NeoForge client launch args count: {}", args.len());
    Ok(args)
}

fn collect_version_args(arr: Option<&Value>, vars: &HashMap<&str, String>, out: &mut Vec<String>) {
    let Some(items) = arr.and_then(|v| v.as_array()) else {
        return;
    };
    for item in items {
        if let Some(s) = item.as_str() {
            out.push(substitute_args(s, vars));
        } else if let Some(obj) = item.as_object() {
            if !rules_allow_linux(obj.get("rules")) {
                continue;
            }
            match obj.get("value") {
                Some(Value::String(s)) => out.push(substitute_args(s, vars)),
                Some(Value::Array(vals)) => {
                    for v in vals {
                        if let Some(s) = v.as_str() {
                            out.push(substitute_args(s, vars));
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn library_group_artifact_key(libs_root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(libs_root).ok()?;
    let comps: Vec<&str> = rel.iter().filter_map(|c| c.to_str()).collect();
    if comps.len() < 3 {
        return None;
    }
    // <group...>/<artifact>/<version>/<file> -> group + artifact + classifier
    let fname = comps.last()?;
    let version = comps[comps.len() - 2];
    let artifact = comps[comps.len() - 3];
    let group = comps[..comps.len() - 3].join(".");
    let suffix = fname
        .strip_prefix(&format!("{artifact}-{version}"))
        .unwrap_or("");
    Some(format!("{group}:{artifact}:{suffix}"))
}
