pub mod agent_builder;
pub mod audit;
pub mod display;
pub mod doctor;
pub mod gradle_launcher;
pub mod paths;
pub mod process;
pub mod production;
pub mod report;
pub mod rpc_client;
pub mod sandbox;
pub mod topology;
pub mod visual;
pub mod watcher;

pub use agent_builder::{build_and_cache_agent, ensure_agent_jar, BuiltAgentJars};
pub use audit::{run_audit, AuditOptions, AuditReport, AuditTargetResult, DEFAULT_IGNORE_PATTERNS};
pub use display::{DisplayConfig, DisplaySession, GpuBackend};
pub use doctor::{run_doctor, CheckItem, CheckStatus, DoctorReport};
pub use gradle_launcher::{
    detect_subproject, launch_gradle_instance, GradleLaunchConfig, RunningInstance,
};
pub use paths::{
    agent_cache_dir, agent_jar_path, cache_root, find_agent_project_dir, runtime_cache_dir,
};
pub use process::ManagedProcess;
pub use production::{
    build_http_client, discover_target_mod_jars, launch_production_instance,
    resolve_mod_dependency, MavenCoord, ProductionLaunchConfig,
};
pub use report::{
    print_run_summary, save_failure_bundle, write_json_report, write_junit_xml, CaseReport,
    RunReport, ScenarioReport,
};
pub use rpc_client::RpcClient;
pub use sandbox::{allocate_free_port, generate_rpc_token, Sandbox};
pub use topology::{RunningClient, TestCluster};
pub use visual::{
    assert_non_blank_image, compare_or_update_snapshot, compute_dssim, generate_diff_image,
    VisualCheckResult,
};
