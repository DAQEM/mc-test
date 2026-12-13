use anyhow::Result;
use clap::{Parser, Subcommand};
use mc_test_core::{
    build_and_cache_agent, print_run_summary, run_audit, run_doctor, AuditOptions, CheckStatus,
};
use mc_test_protocol::{Loader, Role};
use mc_test_scenarios::{init_repo, run_suite, LauncherMode, RunOptions};
use std::path::PathBuf;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "mc-test",
    version,
    about = "Rust-orchestrated multi-loader in-game test harness for Minecraft 26.x"
)]
struct Cli {
    /// Enable verbose logging
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Check Java 25, Gradle, Xvfb, Mesa Lavapipe/LLVMpipe, and cached agent jars
    Doctor {
        /// Target Minecraft version
        #[arg(long, default_value = "26.3")]
        mc: String,
        /// Optional path to the mc-test agent Gradle project
        #[arg(long)]
        agent_dir: Option<PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Build Fabric & NeoForge mc-test-agent jars and cache them locally
    BuildAgent {
        /// Target Minecraft version
        #[arg(long, default_value = "26.3")]
        mc: String,
        /// Optional path to the agent Gradle directory
        #[arg(long)]
        agent_dir: Option<PathBuf>,
    },
    /// Tier-1 boot + MixinEnvironment.audit() + mod-load verification
    Audit {
        /// Path to the target mod repository
        repo: PathBuf,
        /// Target Minecraft version
        #[arg(long, default_value = "26.3")]
        mc: String,
        /// Comma-separated loaders (fabric,neoforge)
        #[arg(long, value_delimiter = ',', default_value = "fabric,neoforge")]
        loaders: Vec<Loader>,
        /// Comma-separated sides (server,client)
        #[arg(long, value_delimiter = ',', default_value = "server")]
        sides: Vec<Role>,
        /// Run client visibly on active desktop display instead of Xvfb
        #[arg(long)]
        headed: bool,
        /// Startup timeout in seconds
        #[arg(long, default_value_t = 180)]
        timeout: u64,
        /// Optional path to the agent Gradle directory
        #[arg(long)]
        agent_dir: Option<PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Run declarative YAML scenario suite for a mod repository
    Run {
        /// Path to the target mod repository
        repo: PathBuf,
        /// Optional override for suite directory (defaults to <repo>/mc-test)
        #[arg(long)]
        suite: Option<PathBuf>,
        /// Comma-separated loaders (fabric,neoforge)
        #[arg(long, value_delimiter = ',')]
        loaders: Option<Vec<Loader>>,
        /// Glob filter for scenario/case names
        #[arg(long)]
        filter: Option<String>,
        /// Run client visibly on active desktop display instead of Xvfb
        #[arg(long)]
        headed: bool,
        /// Override launcher mode (gradle_dev | production)
        #[arg(long)]
        mode: Option<String>,
        /// Path to write JUnit XML report
        #[arg(long)]
        junit: Option<PathBuf>,
        /// Directory to save JSON report, screenshots, and failure artifacts
        #[arg(long, default_value = "mc-test-results")]
        output_dir: PathBuf,
        /// Optional path to the agent Gradle directory
        #[arg(long)]
        agent_dir: Option<PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Regenerate visual golden snapshot baselines
    UpdateSnapshots {
        /// Path to the target mod repository
        repo: PathBuf,
        /// Optional override for suite directory (defaults to <repo>/mc-test)
        #[arg(long)]
        suite: Option<PathBuf>,
        /// Comma-separated loaders (fabric,neoforge)
        #[arg(long, value_delimiter = ',')]
        loaders: Option<Vec<Loader>>,
        /// Glob filter for scenario/case names
        #[arg(long)]
        filter: Option<String>,
        /// Run client visibly on active desktop display instead of Xvfb
        #[arg(long)]
        headed: bool,
        /// Directory to save run outputs
        #[arg(long, default_value = "mc-test-results")]
        output_dir: PathBuf,
        /// Optional path to the agent Gradle directory
        #[arg(long)]
        agent_dir: Option<PathBuf>,
    },
    /// Scaffold mc-test/config.yaml and a starter scenario in a mod repository
    Init {
        /// Path to the target mod repository
        repo: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    let filter = if cli.verbose {
        EnvFilter::new("debug")
    } else {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
    };
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    match cli.command {
        Commands::Doctor {
            mc,
            agent_dir,
            json,
        } => {
            let report = run_doctor(&mc, agent_dir.as_deref());
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("mc-test doctor (Minecraft {})", report.mc_version);
                println!("{}", "=".repeat(56));
                for item in &report.checks {
                    let badge = match item.status {
                        CheckStatus::Ok => "[ OK ]",
                        CheckStatus::Warn => "[WARN]",
                        CheckStatus::Missing => "[FAIL]",
                    };
                    println!("{badge} {:<28} {}", item.name, item.detail);
                    if let Some(hint) = &item.hint {
                        println!("       -> {hint}");
                    }
                }
            }
            if !report.ok {
                std::process::exit(1);
            }
            Ok(())
        }
        Commands::BuildAgent { mc, agent_dir } => {
            let jars = build_and_cache_agent(&mc, agent_dir.as_deref())?;
            println!("Built and cached mc-test-agent for Minecraft {mc}:");
            println!("  Fabric:   {}", jars.fabric.display());
            println!("  NeoForge: {}", jars.neoforge.display());
            Ok(())
        }
        Commands::Audit {
            repo,
            mc,
            loaders,
            sides,
            headed,
            timeout,
            agent_dir,
            json,
        } => {
            let opts = AuditOptions {
                repo_dir: repo,
                mc_version: mc,
                loaders,
                sides,
                headed,
                timeout: Duration::from_secs(timeout),
                wait_ticks: 5,
                ignore_error_patterns: vec![],
                agent_dir,
                echo_logs: cli.verbose,
            };
            let report = run_audit(&opts).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("mc-test audit: {}", report.repo);
                println!("{}", "=".repeat(64));
                for r in &report.results {
                    let badge = if r.passed { "[PASS]" } else { "[FAIL]" };
                    println!(
                        "{badge} {:<8} {:<6} | mixins={} | mods={} | errors={} | {:.1}s",
                        r.loader,
                        r.side,
                        if r.mixin_audit_ok { "ok" } else { "FAIL" },
                        r.loaded_mods.len(),
                        r.unexpected_errors.len(),
                        r.duration_ms as f64 / 1000.0
                    );
                    if let Some(reason) = &r.failure_reason {
                        println!("       -> {reason}");
                    }
                    for err in &r.unexpected_errors {
                        println!("       [{}] {}: {}", err.level, err.logger, err.message);
                    }
                }
            }
            if !report.passed {
                std::process::exit(1);
            }
            Ok(())
        }
        Commands::Run {
            repo,
            suite,
            loaders,
            filter,
            headed,
            mode,
            junit,
            output_dir,
            agent_dir,
            json,
        } => {
            let mode_override = match mode.as_deref() {
                None => None,
                Some("gradle_dev") | Some("gradle-dev") => Some(LauncherMode::GradleDev),
                Some("production") | Some("prod") => Some(LauncherMode::Production),
                Some(other) => anyhow::bail!("Unknown launcher mode '{other}' (expected gradle_dev | production)"),
            };
            let opts = RunOptions {
                repo_dir: repo,
                suite_dir: suite,
                loaders,
                filter,
                headed,
                update_snapshots: false,
                junit_path: junit,
                output_dir,
                agent_dir,
                echo_logs: cli.verbose,
                mode_override,
            };
            let report = run_suite(&opts).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_run_summary(&report);
            }
            if !report.passed {
                std::process::exit(1);
            }
            Ok(())
        }
        Commands::UpdateSnapshots {
            repo,
            suite,
            loaders,
            filter,
            headed,
            output_dir,
            agent_dir,
        } => {
            let opts = RunOptions {
                repo_dir: repo,
                suite_dir: suite,
                loaders,
                filter,
                headed,
                update_snapshots: true,
                junit_path: None,
                output_dir,
                agent_dir,
                echo_logs: cli.verbose,
                mode_override: None,
            };
            let report = run_suite(&opts).await?;
            print_run_summary(&report);
            if !report.passed {
                std::process::exit(1);
            }
            Ok(())
        }
        Commands::Init { repo } => {
            let created = init_repo(&repo)?;
            if created.is_empty() {
                println!("mc-test suite already initialized in {}/mc-test", repo.display());
            } else {
                println!("Initialized mc-test suite:");
                for p in created {
                    println!("  + {}", p.display());
                }
            }
            Ok(())
        }
    }
}
