use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use mc_test_core::{run_doctor, CheckStatus};
use mc_test_protocol::{Loader, Role};
use std::path::PathBuf;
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
    },
    /// Run declarative YAML scenario suite for a mod repository
    Run {
        /// Path to the target mod repository
        repo: PathBuf,
        /// Comma-separated loaders (fabric,neoforge)
        #[arg(long, value_delimiter = ',')]
        loaders: Option<Vec<Loader>>,
        /// Glob filter for scenario/case names
        #[arg(long)]
        filter: Option<String>,
        /// Run client visibly on active desktop display instead of Xvfb
        #[arg(long)]
        headed: bool,
        /// Path to write JUnit XML report
        #[arg(long)]
        junit: Option<PathBuf>,
        /// Directory to save JSON report and failure artifacts
        #[arg(long)]
        output_dir: Option<PathBuf>,
    },
    /// Regenerate visual golden snapshot baselines
    UpdateSnapshots {
        /// Path to the target mod repository
        repo: PathBuf,
        /// Comma-separated loaders (fabric,neoforge)
        #[arg(long, value_delimiter = ',')]
        loaders: Option<Vec<Loader>>,
        /// Glob filter for scenario/case names
        #[arg(long)]
        filter: Option<String>,
        /// Run client visibly on active desktop display instead of Xvfb
        #[arg(long)]
        headed: bool,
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
        Commands::BuildAgent { .. }
        | Commands::Audit { .. }
        | Commands::Run { .. }
        | Commands::UpdateSnapshots { .. }
        | Commands::Init { .. } => {
            bail!("This subcommand will be enabled in upcoming milestones (currently completing Milestone 1).")
        }
    }
}
