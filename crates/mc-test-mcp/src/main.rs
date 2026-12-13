use anyhow::{anyhow, Result};
use mc_test_core::{run_audit, run_doctor, AuditOptions};
use mc_test_protocol::{Loader, Role};
use mc_test_scenarios::{run_suite, LauncherMode, RunOptions};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing_subscriber::EnvFilter;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

#[tokio::main]
async fn main() -> Result<()> {
    // Log strictly to stderr so stdout remains pure MCP JSON-RPC 2.0 frames.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .with_target(false)
        .init();

    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp) = handle_jsonrpc_line(trimmed).await {
            let encoded = serde_json::to_string(&resp)?;
            stdout.write_all(encoded.as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

pub async fn handle_jsonrpc_line(raw: &str) -> Option<Value> {
    let req: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("Parse error: {e}") }
            }));
        }
    };

    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no id) require no response
    let id = id?;

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": "mc-test-mcp",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => handle_tool_call(&params).await,
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": res
        }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        }),
    })
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "mc_test_doctor",
            "description": "Check Java 25, Gradle wrapper, Xvfb/Display, Mesa Lavapipe/LLVMpipe, and cached mc-test-agent jars.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mc_version": { "type": "string", "default": "26.3", "description": "Target Minecraft version." },
                    "agent_dir": { "type": "string", "description": "Optional path to mc-test agent Gradle directory." }
                }
            }
        },
        {
            "name": "mc_test_audit",
            "description": "Run Tier-1 boot + MixinEnvironment.audit() + mod-load verification against a target Minecraft mod repository.",
            "inputSchema": {
                "type": "object",
                "required": ["repo"],
                "properties": {
                    "repo": { "type": "string", "description": "Absolute path to the target mod repository." },
                    "mc_version": { "type": "string", "default": "26.3" },
                    "loaders": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["fabric", "neoforge"] },
                        "default": ["fabric", "neoforge"]
                    },
                    "sides": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["server", "client"] },
                        "default": ["server"]
                    },
                    "headed": { "type": "boolean", "default": false },
                    "timeout_secs": { "type": "integer", "default": 180 }
                }
            }
        },
        {
            "name": "mc_test_run",
            "description": "Run declarative YAML in-game scenarios across Fabric/NeoForge and return structured pass/fail, captured errors, stacktraces, and absolute paths to screenshots and failure artifacts.",
            "inputSchema": {
                "type": "object",
                "required": ["repo"],
                "properties": {
                    "repo": { "type": "string", "description": "Absolute path to the target mod repository." },
                    "suite_dir": { "type": "string", "description": "Optional override for suite directory (defaults to <repo>/mc-test)." },
                    "loaders": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["fabric", "neoforge"] }
                    },
                    "filter": { "type": "string", "description": "Glob filter matching scenario or case names." },
                    "headed": { "type": "boolean", "default": false },
                    "mode": { "type": "string", "enum": ["gradle_dev", "production"], "description": "Optional launcher mode override." },
                    "junit_path": { "type": "string", "description": "Optional path to write JUnit XML report." },
                    "output_dir": { "type": "string", "default": "mc-test-results", "description": "Directory to write report.json, screenshots, and failure artifacts." }
                }
            }
        },
        {
            "name": "mc_test_read_artifacts",
            "description": "Inspect report.json, screenshots, visual diffs, captured Log4j2 errors, last screen tree, and tail logs from an mc-test output directory.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "output_dir": { "type": "string", "default": "mc-test-results" },
                    "max_log_lines": { "type": "integer", "default": 80 }
                }
            }
        }
    ])
}

async fn handle_tool_call(params: &Value) -> std::result::Result<Value, (i32, String)> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| (-32602, "Missing tool 'name'".to_string()))?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

    let outcome: Result<(Value, bool)> = match name {
        "mc_test_doctor" => call_doctor(&args),
        "mc_test_audit" => call_audit(&args).await,
        "mc_test_run" => call_run(&args).await,
        "mc_test_read_artifacts" => call_read_artifacts(&args),
        other => return Err((-32601, format!("Unknown tool: {other}"))),
    };

    match outcome {
        Ok((payload, is_error)) => Ok(json!({
            "content": [{
                "type": "text",
                "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
            }],
            "isError": is_error
        })),
        Err(e) => Ok(json!({
            "content": [{
                "type": "text",
                "text": format!("Error executing {name}: {e:#}")
            }],
            "isError": true
        })),
    }
}

fn call_doctor(args: &Value) -> Result<(Value, bool)> {
    let mc = args
        .get("mc_version")
        .and_then(|v| v.as_str())
        .unwrap_or("26.3");
    let agent_dir = args
        .get("agent_dir")
        .and_then(|v| v.as_str())
        .map(PathBuf::from);
    let report = run_doctor(mc, agent_dir.as_deref());
    let is_err = !report.ok;
    Ok((serde_json::to_value(report)?, is_err))
}

async fn call_audit(args: &Value) -> Result<(Value, bool)> {
    let repo = args
        .get("repo")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Missing required argument 'repo'"))?;
    let mc_version = args
        .get("mc_version")
        .and_then(|v| v.as_str())
        .unwrap_or("26.3")
        .to_string();
    let loaders = parse_loaders(args.get("loaders"))?
        .unwrap_or_else(|| vec![Loader::Fabric, Loader::NeoForge]);
    let sides = parse_sides(args.get("sides"))?.unwrap_or_else(|| vec![Role::Server]);
    let headed = args.get("headed").and_then(|v| v.as_bool()).unwrap_or(false);
    let timeout_secs = args
        .get("timeout_secs")
        .and_then(|v| v.as_u64())
        .unwrap_or(180);

    let opts = AuditOptions {
        repo_dir: PathBuf::from(repo),
        mc_version,
        loaders,
        sides,
        headed,
        timeout: Duration::from_secs(timeout_secs),
        wait_ticks: 5,
        ignore_error_patterns: vec![],
        agent_dir: None,
        echo_logs: false,
    };
    let report = run_audit(&opts).await?;
    let is_err = !report.passed;
    Ok((serde_json::to_value(report)?, is_err))
}

async fn call_run(args: &Value) -> Result<(Value, bool)> {
    let repo = args
        .get("repo")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Missing required argument 'repo'"))?;
    let suite_dir = args
        .get("suite_dir")
        .and_then(|v| v.as_str())
        .map(PathBuf::from);
    let loaders = parse_loaders(args.get("loaders"))?;
    let filter = args
        .get("filter")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let headed = args.get("headed").and_then(|v| v.as_bool()).unwrap_or(false);
    let mode_override = match args.get("mode").and_then(|v| v.as_str()) {
        None => None,
        Some("gradle_dev") => Some(LauncherMode::GradleDev),
        Some("production") => Some(LauncherMode::Production),
        Some(other) => anyhow::bail!("Unknown mode '{other}'"),
    };
    let junit_path = args
        .get("junit_path")
        .and_then(|v| v.as_str())
        .map(PathBuf::from);
    let output_dir = PathBuf::from(
        args.get("output_dir")
            .and_then(|v| v.as_str())
            .unwrap_or("mc-test-results"),
    );

    let opts = RunOptions {
        repo_dir: PathBuf::from(repo),
        suite_dir,
        loaders,
        filter,
        headed,
        update_snapshots: false,
        junit_path,
        output_dir,
        agent_dir: None,
        echo_logs: false,
        mode_override,
    };
    let report = run_suite(&opts).await?;
    let is_err = !report.passed;
    Ok((serde_json::to_value(report)?, is_err))
}

fn call_read_artifacts(args: &Value) -> Result<(Value, bool)> {
    let output_dir = PathBuf::from(
        args.get("output_dir")
            .and_then(|v| v.as_str())
            .unwrap_or("mc-test-results"),
    );
    let max_log_lines = args
        .get("max_log_lines")
        .and_then(|v| v.as_u64())
        .unwrap_or(80) as usize;

    let report_path = output_dir.join("report.json");
    let report_json: Option<Value> = if report_path.is_file() {
        Some(serde_json::from_str(&std::fs::read_to_string(&report_path)?)?)
    } else {
        None
    };

    let mut screenshots = Vec::new();
    let mut diffs = Vec::new();
    let mut failure_logs = serde_json::Map::new();
    let mut screens = serde_json::Map::new();
    let mut captured_errors = serde_json::Map::new();

    collect_files_by_ext(&output_dir.join("screenshots"), "png", &mut screenshots);
    collect_files_by_ext(&output_dir.join("diffs"), "png", &mut diffs);

    let artifacts_root = output_dir.join("artifacts");
    if artifacts_root.is_dir() {
        let mut all_files = Vec::new();
        collect_all_files(&artifacts_root, &mut all_files);
        for f in all_files {
            let rel = f
                .strip_prefix(&artifacts_root)
                .unwrap_or(&f)
                .to_string_lossy()
                .to_string();
            let abs = f.canonicalize().unwrap_or(f.clone());
            match f.extension().and_then(|s| s.to_str()) {
                Some("png") => screenshots.push(abs.to_string_lossy().to_string()),
                Some("log") => {
                    if let Ok(raw) = std::fs::read_to_string(&f) {
                        let lines: Vec<&str> = raw.lines().collect();
                        let start = lines.len().saturating_sub(max_log_lines);
                        failure_logs.insert(rel, Value::String(lines[start..].join("\n")));
                    }
                }
                Some("json") => {
                    if let Ok(raw) = std::fs::read_to_string(&f) {
                        if let Ok(parsed) = serde_json::from_str::<Value>(&raw) {
                            if rel.ends_with("last_screen.json") {
                                screens.insert(rel, parsed);
                            } else if rel.ends_with("captured_errors.json") {
                                captured_errors.insert(rel, parsed);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    Ok((
        json!({
            "output_dir": output_dir.canonicalize().unwrap_or(output_dir).to_string_lossy(),
            "report": report_json,
            "screenshots": screenshots,
            "diffs": diffs,
            "captured_errors": captured_errors,
            "last_screens": screens,
            "failure_logs_tail": failure_logs,
        }),
        false,
    ))
}

fn collect_files_by_ext(dir: &Path, ext: &str, out: &mut Vec<String>) {
    if !dir.is_dir() {
        return;
    }
    let mut files = Vec::new();
    collect_all_files(dir, &mut files);
    for f in files {
        if f.extension().and_then(|s| s.to_str()) == Some(ext) {
            let abs = f.canonicalize().unwrap_or(f);
            out.push(abs.to_string_lossy().to_string());
        }
    }
}

fn collect_all_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                collect_all_files(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

fn parse_loaders(val: Option<&Value>) -> Result<Option<Vec<Loader>>> {
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| anyhow!("Loader entry must be a string"))?;
        out.push(s.parse().map_err(|e: String| anyhow!(e))?);
    }
    Ok(Some(out))
}

fn parse_sides(val: Option<&Value>) -> Result<Option<Vec<Role>>> {
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| anyhow!("Side entry must be a string"))?;
        out.push(s.parse().map_err(|e: String| anyhow!(e))?);
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn handles_mcp_initialize_list_and_doctor() {
        let init = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        )
        .await
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "mc-test-mcp");

        let list = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
        )
        .await
        .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 4);

        let doc = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"mc_test_doctor","arguments":{"mc_version":"26.3"}}}"#,
        )
        .await
        .unwrap();
        let text = doc["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("Java 25+"));
    }
}
