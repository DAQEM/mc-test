use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Scaffolds `<repo>/mc-test/config.yaml` and `<repo>/mc-test/scenarios/smoke.yaml`.
pub fn init_repo(repo_dir: &Path) -> Result<Vec<PathBuf>> {
    let mod_id = detect_mod_id(repo_dir).unwrap_or_else(|| "mymod".to_string());
    let mc_version = detect_mc_version(repo_dir).unwrap_or_else(|| "26.3".to_string());

    let suite_dir = repo_dir.join("mc-test");
    let scenarios_dir = suite_dir.join("scenarios");
    std::fs::create_dir_all(&scenarios_dir)?;

    let mut created = Vec::new();
    let cfg_path = suite_dir.join("config.yaml");
    if !cfg_path.exists() {
        let cfg = format!(
            r#"mod_id: {mod_id}
mc_version: "{mc_version}"
loaders: [fabric, neoforge]
launcher:
  mode: gradle_dev
error_policy:
  fail_on_log_error: true
  ignore_patterns: []
"#
        );
        std::fs::write(&cfg_path, cfg)
            .with_context(|| format!("Failed to write {}", cfg_path.display()))?;
        created.push(cfg_path);
    }

    let smoke_path = scenarios_dir.join("smoke.yaml");
    if !smoke_path.exists() {
        let smoke = format!(
            r#"name: {mod_id}_smoke
topology:
  server: true
  clients: [alice]

setup:
  - server.audit_mixins: {{}}
  - client.alice.audit_mixins: {{}}
  - client.alice.connect: {{}}
  - server.wait_ticks: {{ ticks: 10 }}

cases:
  - name: mod_loaded_on_both_sides
    steps:
      - server.hello: {{ save_as: srv }}
      - client.alice.hello: {{ save_as: cli }}
      - assert:
          expr: "srv.mods contains '{mod_id}' && cli.mods contains '{mod_id}'"

  - name: player_can_join_and_move
    steps:
      - client.alice.player.query: {{ save_as: before }}
      - client.alice.input.move: {{ forward: true, ticks: 8 }}
      - client.alice.player.query: {{ save_as: after }}
      - assert:
          expr: "after.pos[0] != before.pos[0] || after.pos[2] != before.pos[2]"
"#
        );
        std::fs::write(&smoke_path, smoke)
            .with_context(|| format!("Failed to write {}", smoke_path.display()))?;
        created.push(smoke_path);
    }

    Ok(created)
}

fn detect_mod_id(repo_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(repo_dir.join("gradle.properties")).ok()?;
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "mod_id" && !v.trim().is_empty() {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

fn detect_mc_version(repo_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(repo_dir.join("gradle.properties")).ok()?;
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "minecraft_version" && !v.trim().is_empty() {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}
