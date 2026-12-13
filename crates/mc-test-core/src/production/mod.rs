pub mod deps;
pub mod launcher;
pub mod mojang;

pub use deps::{
    discover_target_mod_jars, resolve_maven_artifact, resolve_mod_dependency, MavenCoord,
    DEFAULT_MAVEN_REPOS,
};
pub use launcher::{build_http_client, launch_production_instance, ProductionLaunchConfig};
pub use mojang::{ensure_vanilla_client_runtime, ensure_version_json, offline_player_uuid};
