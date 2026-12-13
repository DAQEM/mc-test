use anyhow::{bail, Result};
use mc_test_core::{DisplayConfig, GradleLaunchConfig, TestCluster};
use mc_test_protocol::{
    ClientConnectParams, ClientConnectResult, ClientPlayerQueryResult, GetBlockParams,
    GetBlockResult, KeyInputParams, Loader, MoveInputParams, MoveInputResult, PlayerNameParams,
    PlayerQueryResult, Role, ScreenInspectResult, ScreenshotParams, ScreenshotResult,
    SetBlockParams,
};
use serde_json::json;
use std::path::PathBuf;

fn target_repo_from_env() -> Result<PathBuf> {
    let raw = std::env::var("MC_TEST_E2E_REPO").map_err(|_| {
        anyhow::anyhow!(
            "Set MC_TEST_E2E_REPO=/path/to/mod-repo to run the live client/server E2E test"
        )
    })?;
    let path = PathBuf::from(raw);
    if !path.is_dir() {
        bail!("MC_TEST_E2E_REPO does not exist: {}", path.display());
    }
    Ok(path)
}

async fn run_e2e_for_loader(repo: &PathBuf, loader: Loader) -> Result<()> {
    let headed = std::env::var("MC_TEST_HEADED").ok().as_deref() == Some("1");
    let mut cluster = TestCluster::new(loader, &format!("e2e-{loader}"))?;

    // 1. Start dedicated server & audit mixins
    let srv_cfg = GradleLaunchConfig::new(repo.clone(), loader, Role::Server, "26.3");
    cluster.start_gradle_server(srv_cfg).await?;
    let game_port = cluster.server_port().expect("server port assigned");

    let srv_audit = cluster.server_rpc()?.audit_mixins().await?;
    assert!(
        srv_audit.ok,
        "[{loader}] Server mixin audit failed: {:?}",
        srv_audit.error
    );

    // Place a diamond block to verify persistence across server.restart
    let _: serde_json::Value = cluster
        .server_rpc()?
        .call(
            "server.world.set_block",
            &SetBlockParams {
                pos: [5, 4, 5],
                block: "minecraft:diamond_block".into(),
                properties: None,
                dimension: None,
            },
        )
        .await?;

    // 2. Start real client & audit client mixins
    let cli_cfg = GradleLaunchConfig::new(repo.clone(), loader, Role::Client, "26.3");
    let dcfg = DisplayConfig {
        headed,
        ..DisplayConfig::default()
    };
    cluster.start_gradle_client("alice", cli_cfg, &dcfg).await?;

    let cli_audit = cluster.client_rpc("alice")?.audit_mixins().await?;
    assert!(
        cli_audit.ok,
        "[{loader}] Client mixin audit failed: {:?}",
        cli_audit.error
    );

    // 3. Connect client to dedicated server
    let conn: ClientConnectResult = cluster
        .client_rpc("alice")?
        .call(
            "client.connect",
            &ClientConnectParams {
                host: "127.0.0.1".into(),
                port: game_port,
                username: Some("alice".into()),
                timeout_ms: Some(30_000),
            },
        )
        .await?;
    assert!(conn.connected);
    cluster.server_rpc()?.server_wait_ticks(10).await?;

    // 4. Walk forward 10 ticks and verify movement synced to both sides
    let before: ClientPlayerQueryResult = cluster
        .client_rpc("alice")?
        .call("client.player.query", &json!({}))
        .await?;
    let moved: MoveInputResult = cluster
        .client_rpc("alice")?
        .call(
            "client.input.move",
            &MoveInputParams {
                forward: true,
                ticks: 10,
                ..Default::default()
            },
        )
        .await?;
    cluster.server_rpc()?.server_wait_ticks(4).await?;
    let dist_sq = (moved.end_pos[0] - before.pos[0]).powi(2)
        + (moved.end_pos[2] - before.pos[2]).powi(2);
    assert!(
        dist_sq > 0.05,
        "[{loader}] Expected client to move forward, before={:?}, after={:?}",
        before.pos,
        moved.end_pos
    );

    let srv_player: PlayerQueryResult = cluster
        .server_rpc()?
        .call("server.player.query", &PlayerNameParams { name: "alice".into() })
        .await?;
    assert_eq!(srv_player.name, "alice");

    // 5. Capture in-world screenshot, open vanilla Pause screen via Escape, inspect, capture screen PNG, and assert diff
    let world_shot_path = cluster.sandbox.root().join(format!("world-{loader}.png"));
    let world_shot: ScreenshotResult = cluster
        .client_rpc("alice")?
        .call(
            "client.screenshot",
            &ScreenshotParams {
                path: world_shot_path.to_string_lossy().to_string(),
                downscale: Some(1),
            },
        )
        .await?;
    assert!(world_shot.width > 0 && world_shot.height > 0);
    let img_world = image::open(&world_shot.path)?.to_rgb8();
    let first_px = img_world.get_pixel(0, 0);
    assert!(
        img_world.pixels().any(|p| p != first_px),
        "[{loader}] Captured screenshot appears completely blank/uniform"
    );

    let _: serde_json::Value = cluster
        .client_rpc("alice")?
        .call(
            "client.input.key",
            &KeyInputParams {
                key: "key.keyboard.escape".into(),
                action: "tap".into(),
                modifiers: None,
                hold_ticks: Some(1),
            },
        )
        .await?;
    cluster.client_rpc("alice")?.client_wait_ticks(4).await?;

    let screen: ScreenInspectResult = cluster
        .client_rpc("alice")?
        .call("client.screen.inspect", &json!({}))
        .await?;
    assert!(screen.open, "[{loader}] Expected PauseScreen to be open");

    let pause_shot_path = cluster.sandbox.root().join(format!("pause-{loader}.png"));
    let pause_shot: ScreenshotResult = cluster
        .client_rpc("alice")?
        .call(
            "client.screenshot",
            &ScreenshotParams {
                path: pause_shot_path.to_string_lossy().to_string(),
                downscale: Some(1),
            },
        )
        .await?;
    let img_pause = image::open(&pause_shot.path)?.to_rgb8();
    assert_ne!(
        img_world.as_raw(),
        img_pause.as_raw(),
        "[{loader}] Expected PauseScreen screenshot to differ from in-world screenshot"
    );

    let _: serde_json::Value = cluster
        .client_rpc("alice")?
        .call("client.screen.close", &json!({}))
        .await?;

    // 6. Disconnect client cleanly
    let _: serde_json::Value = cluster
        .client_rpc("alice")?
        .call("client.disconnect", &json!({}))
        .await?;
    cluster.client_rpc("alice")?.client_wait_ticks(3).await?;

    // 7. Restart server and verify placed block persisted across restart
    cluster.restart_server().await?;
    let persisted: GetBlockResult = cluster
        .server_rpc()?
        .call(
            "server.world.get_block",
            &GetBlockParams {
                pos: [5, 4, 5],
                dimension: None,
            },
        )
        .await?;
    assert_eq!(persisted.block, "minecraft:diamond_block");

    cluster.shutdown().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "Set MC_TEST_E2E_REPO=/path/to/mod-repo (and optionally MC_TEST_HEADED=1) to run"]
async fn fabric_and_neoforge_client_server_e2e() -> Result<()> {
    let repo = target_repo_from_env()?;
    run_e2e_for_loader(&repo, Loader::Fabric).await?;
    run_e2e_for_loader(&repo, Loader::NeoForge).await?;
    Ok(())
}
