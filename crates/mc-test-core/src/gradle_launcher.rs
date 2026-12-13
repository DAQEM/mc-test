use anyhow::{bail, Context, Result};
use mc_test_protocol::{Loader, ReadySignal, Role};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tracing::info;

use crate::agent_builder::ensure_agent_jar;
use crate::process::ManagedProcess;
use crate::rpc_client::RpcClient;
use crate::sandbox::{allocate_free_port, generate_rpc_token, Sandbox};

/// Configuration for launching a Minecraft server or client via a mod repo's Gradle build
/// using an ephemeral `--init-script` (zero edits to the target repo).
#[derive(Debug, Clone)]
pub struct GradleLaunchConfig {
    pub repo_dir: PathBuf,
    pub loader: Loader,
    pub role: Role,
    pub mc_version: String,
    /// Optional explicit Gradle subproject (e.g. `:testmod-fabric`). Auto-detected if None.
    pub subproject: Option<String>,
    /// Optional explicit agent project dir for on-demand building.
    pub agent_dir: Option<PathBuf>,
    /// Extra mod jars to inject onto runtimeClasspath alongside the agent.
    pub extra_jars: Vec<PathBuf>,
    /// Extra JVM args (`-D...`, `-Xmx...`, etc.).
    pub extra_jvm_args: Vec<String>,
    /// Extra environment variables (e.g. DISPLAY / VK_ICD_FILENAMES for client).
    pub extra_env: Vec<(String, String)>,
    /// Client username (used for offline multi-client distinction).
    pub username: Option<String>,
    /// Server game port (used only when role == Server; allocated if None).
    pub server_game_port: Option<u16>,
    /// Extra server.properties overrides.
    pub server_properties: BTreeMap<String, String>,
    /// Startup timeout.
    pub startup_timeout: Duration,
    /// Echo JVM stdout/stderr to info logs.
    pub echo_logs: bool,
}

impl GradleLaunchConfig {
    pub fn new(repo_dir: PathBuf, loader: Loader, role: Role, mc_version: impl Into<String>) -> Self {
        Self {
            repo_dir,
            loader,
            role,
            mc_version: mc_version.into(),
            subproject: None,
            agent_dir: None,
            extra_jars: Vec::new(),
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

/// A live Minecraft JVM instance managed by `mc-test` with an active JSON-RPC client.
pub struct RunningInstance {
    pub role: Role,
    pub loader: Loader,
    pub rpc_port: u16,
    pub rpc_token: String,
    pub game_port: Option<u16>,
    pub ready: ReadySignal,
    pub rpc: RpcClient,
    pub process: ManagedProcess,
}

impl RunningInstance {
    pub async fn shutdown(mut self) -> Result<()> {
        let _ = self.rpc.shutdown().await;
        self.process.wait_exit_or_kill(Duration::from_secs(15)).await;
        Ok(())
    }
}

/// Auto-detects the Gradle subproject to launch for a given loader.
/// Prefers `:testmod-<loader>`, falling back to `:<loader>`.
pub fn detect_subproject(repo_dir: &Path, loader: Loader) -> Result<String> {
    let settings = read_settings_gradle(repo_dir);
    let preferred = format!("testmod-{loader}");
    let fallback = loader.to_string();

    if has_subproject(repo_dir, settings.as_deref(), &preferred) {
        return Ok(format!(":{preferred}"));
    }
    if has_subproject(repo_dir, settings.as_deref(), &fallback) {
        return Ok(format!(":{fallback}"));
    }
    bail!(
        "Could not find ':{preferred}' or ':{fallback}' subproject in {}",
        repo_dir.display()
    )
}

fn read_settings_gradle(repo_dir: &Path) -> Option<String> {
    for name in ["settings.gradle", "settings.gradle.kts"] {
        let p = repo_dir.join(name);
        if p.exists() {
            if let Ok(content) = std::fs::read_to_string(&p) {
                return Some(content);
            }
        }
    }
    None
}

fn has_subproject(repo_dir: &Path, settings: Option<&str>, name: &str) -> bool {
    if let Some(s) = settings {
        if s.contains(&format!("\"{name}\"")) || s.contains(&format!("'{name}'")) {
            return true;
        }
    }
    repo_dir.join(name).join("build.gradle").exists()
        || repo_dir.join(name).join("build.gradle.kts").exists()
}

/// Launches a Minecraft server or client via `./gradlew --init-script ...` without touching
/// any file inside `config.repo_dir`.
pub async fn launch_gradle_instance(
    config: &GradleLaunchConfig,
    sandbox: &Sandbox,
    instance_name: &str,
) -> Result<RunningInstance> {
    let repo_dir = config
        .repo_dir
        .canonicalize()
        .with_context(|| format!("Invalid repo path: {}", config.repo_dir.display()))?;
    let gradlew = repo_dir.join("gradlew");
    if !gradlew.exists() {
        bail!("Gradle wrapper not found at {}", gradlew.display());
    }

    let subproject = match &config.subproject {
        Some(sp) => {
            if sp.starts_with(':') {
                sp.clone()
            } else {
                format!(":{sp}")
            }
        }
        None => detect_subproject(&repo_dir, config.loader)?,
    };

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

    let init_dir = sandbox.init_scripts_dir();
    std::fs::create_dir_all(&init_dir)?;
    let init_script_path = init_dir.join(format!("inject-{instance_name}-{}.gradle", config.loader));

    let script = render_init_script(
        &subproject,
        config.loader,
        config.role,
        &agent_jar,
        &config.extra_jars,
        &run_dir,
        rpc_port,
        &rpc_token,
        config.username.as_deref(),
        &config.extra_jvm_args,
    );
    std::fs::write(&init_script_path, script)
        .with_context(|| format!("Failed to write init script {}", init_script_path.display()))?;

    let gradle_task = match config.role {
        Role::Server => format!("{subproject}:runServer"),
        Role::Client => format!("{subproject}:runClient"),
    };

    info!(
        "Launching {} {} via Gradle ({}) in sandbox {}",
        config.loader,
        config.role,
        gradle_task,
        run_dir.display()
    );

    let args = vec![
        gradlew.to_string_lossy().to_string(),
        "--no-daemon".to_string(),
        "--console=plain".to_string(),
        "--init-script".to_string(),
        init_script_path.to_string_lossy().to_string(),
        gradle_task,
    ];

    let label = format!("{}-{}-{}", config.loader, config.role, instance_name);
    let mut process = ManagedProcess::spawn(
        label,
        Path::new("sh"),
        &args,
        &repo_dir,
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

#[allow(clippy::too_many_arguments)]
fn render_init_script(
    subproject: &str,
    loader: Loader,
    role: Role,
    agent_jar: &Path,
    extra_jars: &[PathBuf],
    run_dir: &Path,
    rpc_port: u16,
    rpc_token: &str,
    username: Option<&str>,
    extra_jvm_args: &[String],
) -> String {
    let mut all_jars = vec![agent_jar.to_path_buf()];
    all_jars.extend(extra_jars.iter().cloned());

    let jars_groovy = all_jars
        .iter()
        .map(|p| format!("'{}'", escape_groovy(&p.to_string_lossy())))
        .collect::<Vec<_>>()
        .join(", ");

    let run_dir_str = escape_groovy(&run_dir.to_string_lossy());
    let token_str = escape_groovy(rpc_token);
    let role_str = role.to_string();
    let run_name = match role {
        Role::Server => "server",
        Role::Client => "client",
    };

    let extra_vm_lines = extra_jvm_args
        .iter()
        .map(|arg| escape_groovy(arg))
        .collect::<Vec<_>>();

    match loader {
        Loader::Fabric => {
            let mut extra_vm = String::new();
            for a in &extra_vm_lines {
                extra_vm.push_str(&format!("                runCfg.vmArg('{a}')\n"));
            }
            let extra_prog = match (role, username) {
                (Role::Server, _) => "                runCfg.programArg('nogui')\n".to_string(),
                (Role::Client, Some(user)) => {
                    let u = escape_groovy(user);
                    format!("                runCfg.programArgs('--username', '{u}')\n")
                }
                _ => String::new(),
            };
            let task_name = match role {
                Role::Server => "runServer",
                Role::Client => "runClient",
            };
            format!(
                r#"allprojects {{ proj ->
    if (proj.path == '{subproject}') {{
        proj.afterEvaluate {{
            proj.dependencies.add('runtimeOnly', proj.files({jars_groovy}))
            def targetRunDir = java.nio.file.Paths.get('{run_dir_str}').toAbsolutePath().normalize()
            def relRunDir = proj.projectDir.toPath().toAbsolutePath().normalize().relativize(targetRunDir).toString()
            def loomExt = proj.extensions.findByName('loom')
            if (loomExt != null) {{
                def runCfg = loomExt.runs.findByName('{run_name}')
                if (runCfg != null) {{
                    runCfg.runDir(relRunDir)
                    runCfg.vmArg('-Dmc.test.rpc.port={rpc_port}')
                    runCfg.vmArg('-Dmc.test.rpc.token={token_str}')
                    runCfg.vmArg('-Dmc.test.role={role_str}')
{extra_vm}{extra_prog}                }}
            }}
            proj.tasks.matching {{ it.name == '{task_name}' }}.configureEach {{ t ->
                t.doFirst {{
                    t.workingDir = targetRunDir.toFile()
                }}
            }}
        }}
    }}
}}
"#
            )
        }
        Loader::NeoForge => {
            let mut extra_vm = String::new();
            for a in &extra_vm_lines {
                extra_vm.push_str(&format!("                runCfg.jvmArgument('{a}')\n"));
            }
            let extra_prog = match (role, username) {
                (Role::Server, _) => {
                    "                runCfg.programArgument('--nogui')\n".to_string()
                }
                (Role::Client, Some(user)) => {
                    let u = escape_groovy(user);
                    format!("                runCfg.programArguments.addAll('--username', '{u}')\n")
                }
                _ => String::new(),
            };
            format!(
                r#"allprojects {{ proj ->
    if (proj.path == '{subproject}') {{
        proj.afterEvaluate {{
            proj.dependencies.add('runtimeOnly', proj.files({jars_groovy}))
            def nfExt = proj.extensions.findByName('neoForge')
            if (nfExt != null) {{
                def runCfg = nfExt.runs.findByName('{run_name}')
                if (runCfg != null) {{
                    runCfg.gameDirectory = proj.file('{run_dir_str}')
                    runCfg.systemProperty('mc.test.rpc.port', '{rpc_port}')
                    runCfg.systemProperty('mc.test.rpc.token', '{token_str}')
                    runCfg.systemProperty('mc.test.role', '{role_str}')
{extra_vm}{extra_prog}                }}
            }}
        }}
    }}
}}
"#
            )
        }
    }
}

fn escape_groovy(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_init_scripts_for_both_loaders() {
        let fabric = render_init_script(
            ":testmod-fabric",
            Loader::Fabric,
            Role::Server,
            Path::new("/tmp/agent-fabric.jar"),
            &[],
            Path::new("/tmp/sb/server"),
            54321,
            "tok123",
            None,
            &[],
        );
        assert!(fabric.contains("proj.path == ':testmod-fabric'"));
        assert!(fabric.contains("-Dmc.test.rpc.port=54321"));
        assert!(fabric.contains("runCfg.programArg('nogui')"));

        let nf = render_init_script(
            ":testmod-neoforge",
            Loader::NeoForge,
            Role::Client,
            Path::new("/tmp/agent-neoforge.jar"),
            &[],
            Path::new("/tmp/sb/clients/alice"),
            54322,
            "tok456",
            Some("alice"),
            &[],
        );
        assert!(nf.contains("proj.path == ':testmod-neoforge'"));
        assert!(nf.contains("runCfg.systemProperty('mc.test.rpc.port', '54322')"));
        assert!(nf.contains("'--username', 'alice'"));
    }
}
