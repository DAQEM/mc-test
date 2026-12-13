use mc_test_scenarios::{init_repo, ScenarioSpec, SuiteConfig};
use rusqlite::Connection;
use tempfile::TempDir;

#[test]
fn init_repo_scaffolds_valid_config_and_scenario() {
    let dir = TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("gradle.properties"),
        "mod_id=demo\nminecraft_version=26.3\n",
    )
    .unwrap();

    let created = init_repo(dir.path()).unwrap();
    assert_eq!(created.len(), 2);

    let cfg = SuiteConfig::load(&dir.path().join("mc-test")).unwrap();
    assert_eq!(cfg.mod_id, "demo");
    assert_eq!(cfg.mc_version, "26.3");

    let scen = ScenarioSpec::load(&dir.path().join("mc-test/scenarios/smoke.yaml")).unwrap();
    assert_eq!(scen.name, "demo_smoke");
    assert_eq!(scen.cases.len(), 2);
}

#[test]
fn bundled_sqlite_works_for_grieflogger_style_queries() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("grieflogger.db");
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "CREATE TABLE block_logs (id INTEGER PRIMARY KEY, player TEXT, block TEXT, action TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO block_logs (player, block, action) VALUES ('alice', 'minecraft:diamond_ore', 'break')",
        [],
    )
    .unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM block_logs WHERE player = 'alice'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn all_example_scenarios_parse_cleanly() {
    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let expected = [
        "knot.yaml",
        "arclib.yaml",
        "uilib.yaml",
        "yamlconfig.yaml",
        "itemrestrictions.yaml",
        "jobsplus.yaml",
        "grieflogger.yaml",
    ];
    for name in expected {
        let path = examples_dir.join(name);
        let spec = ScenarioSpec::load(&path)
            .unwrap_or_else(|e| panic!("Failed to parse {}: {e}", path.display()));
        assert!(!spec.name.is_empty());
        assert!(!spec.cases.is_empty());
    }
}
