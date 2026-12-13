use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use mc_test_protocol::{CapturedError, Loader};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::Writer;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseReport {
    pub name: String,
    pub passed: bool,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default)]
    pub unexpected_errors: Vec<CapturedError>,
    #[serde(default)]
    pub screenshots: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioReport {
    pub name: String,
    pub loader: Loader,
    pub passed: bool,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_error: Option<String>,
    pub cases: Vec<CaseReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub repo: String,
    pub mc_version: String,
    pub started_at: DateTime<Utc>,
    pub duration_ms: u64,
    pub passed: bool,
    pub total_cases: usize,
    pub passed_cases: usize,
    pub failed_cases: usize,
    pub scenarios: Vec<ScenarioReport>,
}

impl RunReport {
    pub fn from_scenarios(
        repo: String,
        mc_version: String,
        started_at: DateTime<Utc>,
        duration_ms: u64,
        scenarios: Vec<ScenarioReport>,
    ) -> Self {
        let mut total_cases = 0;
        let mut passed_cases = 0;
        let mut failed_cases = 0;
        let mut all_passed = true;

        for s in &scenarios {
            if !s.passed {
                all_passed = false;
            }
            if s.cases.is_empty() && s.setup_error.is_some() {
                total_cases += 1;
                failed_cases += 1;
            }
            for c in &s.cases {
                total_cases += 1;
                if c.passed {
                    passed_cases += 1;
                } else {
                    failed_cases += 1;
                    all_passed = false;
                }
            }
        }

        Self {
            repo,
            mc_version,
            started_at,
            duration_ms,
            passed: all_passed,
            total_cases,
            passed_cases,
            failed_cases,
            scenarios,
        }
    }
}

pub fn write_json_report(report: &RunReport, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(report)?;
    std::fs::write(path, json).with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(())
}

pub fn write_junit_xml(report: &RunReport, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;

    let mut root = BytesStart::new("testsuites");
    root.push_attribute(("name", "mc-test"));
    root.push_attribute(("tests", report.total_cases.to_string().as_str()));
    root.push_attribute(("failures", report.failed_cases.to_string().as_str()));
    root.push_attribute((
        "time",
        format!("{:.3}", report.duration_ms as f64 / 1000.0).as_str(),
    ));
    writer.write_event(Event::Start(root))?;

    for scen in &report.scenarios {
        let suite_name = format!("{}.{}", scen.loader, scen.name);
        let case_count = if scen.cases.is_empty() && scen.setup_error.is_some() {
            1
        } else {
            scen.cases.len()
        };
        let fail_count = if scen.cases.is_empty() && scen.setup_error.is_some() {
            1
        } else {
            scen.cases.iter().filter(|c| !c.passed).count()
        };

        let mut suite = BytesStart::new("testsuite");
        suite.push_attribute(("name", suite_name.as_str()));
        suite.push_attribute(("tests", case_count.to_string().as_str()));
        suite.push_attribute(("failures", fail_count.to_string().as_str()));
        suite.push_attribute((
            "time",
            format!("{:.3}", scen.duration_ms as f64 / 1000.0).as_str(),
        ));
        writer.write_event(Event::Start(suite))?;

        if let Some(setup_err) = &scen.setup_error {
            let mut tc = BytesStart::new("testcase");
            tc.push_attribute(("classname", suite_name.as_str()));
            tc.push_attribute(("name", "setup"));
            writer.write_event(Event::Start(tc))?;

            let mut fail = BytesStart::new("failure");
            fail.push_attribute(("message", "Scenario setup failed"));
            writer.write_event(Event::Start(fail))?;
            writer.write_event(Event::Text(BytesText::new(setup_err)))?;
            writer.write_event(Event::End(BytesEnd::new("failure")))?;
            writer.write_event(Event::End(BytesEnd::new("testcase")))?;
        }

        for c in &scen.cases {
            let mut tc = BytesStart::new("testcase");
            tc.push_attribute(("classname", suite_name.as_str()));
            tc.push_attribute(("name", c.name.as_str()));
            tc.push_attribute((
                "time",
                format!("{:.3}", c.duration_ms as f64 / 1000.0).as_str(),
            ));
            writer.write_event(Event::Start(tc))?;

            if !c.passed {
                let msg = c
                    .failure_reason
                    .as_deref()
                    .unwrap_or("Test case failed");
                let mut fail = BytesStart::new("failure");
                fail.push_attribute(("message", msg));
                writer.write_event(Event::Start(fail))?;
                let mut body = msg.to_string();
                if !c.unexpected_errors.is_empty() {
                    body.push_str("\n\nCaptured Log4j2 errors:\n");
                    for err in &c.unexpected_errors {
                        body.push_str(&format!("[{}] {}: {}\n", err.level, err.logger, err.message));
                        if let Some(t) = &err.throwable {
                            body.push_str(t);
                            body.push('\n');
                        }
                    }
                }
                writer.write_event(Event::Text(BytesText::new(&body)))?;
                writer.write_event(Event::End(BytesEnd::new("failure")))?;
            }

            writer.write_event(Event::End(BytesEnd::new("testcase")))?;
        }

        writer.write_event(Event::End(BytesEnd::new("testsuite")))?;
    }

    writer.write_event(Event::End(BytesEnd::new("testsuites")))?;
    let bytes = writer.into_inner().into_inner();
    std::fs::write(path, bytes).with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(())
}

/// Saves logs, captured errors, and optional screen JSON into a structured failure bundle directory.
pub fn save_failure_bundle(
    output_dir: &Path,
    loader: Loader,
    scenario: &str,
    case_name: &str,
    logs: &BTreeMap<String, Vec<String>>,
    errors: &[CapturedError],
    screen_json: Option<&serde_json::Value>,
) -> Result<PathBuf> {
    let dir = output_dir
        .join("artifacts")
        .join(loader.to_string())
        .join(sanitize_name(scenario))
        .join(sanitize_name(case_name));
    std::fs::create_dir_all(&dir)?;

    let logs_dir = dir.join("logs");
    std::fs::create_dir_all(&logs_dir)?;
    for (name, lines) in logs {
        let p = logs_dir.join(format!("{name}.log"));
        let _ = std::fs::write(p, lines.join("\n"));
    }

    if !errors.is_empty() {
        let p = dir.join("captured_errors.json");
        let _ = std::fs::write(p, serde_json::to_string_pretty(errors)?);
    }

    if let Some(screen) = screen_json {
        let p = dir.join("last_screen.json");
        let _ = std::fs::write(p, serde_json::to_string_pretty(screen)?);
    }

    Ok(dir)
}

pub fn print_run_summary(report: &RunReport) {
    println!("\nmc-test run: {} (MC {})", report.repo, report.mc_version);
    println!("{}", "=".repeat(72));
    for scen in &report.scenarios {
        let badge = if scen.passed { "[PASS]" } else { "[FAIL]" };
        println!(
            "{badge} {:<8} {:<36} ({:.1}s)",
            scen.loader,
            scen.name,
            scen.duration_ms as f64 / 1000.0
        );
        if let Some(err) = &scen.setup_error {
            println!("       setup FAILED: {err}");
        }
        for c in &scen.cases {
            let cb = if c.passed { "  ok  " } else { " FAIL " };
            println!(
                "       [{cb}] {:<42} ({:.2}s)",
                c.name,
                c.duration_ms as f64 / 1000.0
            );
            if let Some(reason) = &c.failure_reason {
                println!("                -> {reason}");
            }
            if let Some(art) = &c.artifact_dir {
                println!("                artifacts: {}", art.display());
            }
        }
    }
    println!("{}", "-".repeat(72));
    println!(
        "Summary: {} passed, {} failed ({} total) in {:.1}s",
        report.passed_cases,
        report.failed_cases,
        report.total_cases,
        report.duration_ms as f64 / 1000.0
    );
}

fn sanitize_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn writes_valid_junit_and_json_reports() {
        let dir = TempDir::new().unwrap();
        let report = RunReport::from_scenarios(
            "/repo/example-mod".into(),
            "26.3".into(),
            Utc::now(),
            12500,
            vec![ScenarioReport {
                name: "example_e2e".into(),
                loader: Loader::Fabric,
                passed: true,
                duration_ms: 12500,
                setup_error: None,
                cases: vec![CaseReport {
                    name: "smoke_case".into(),
                    passed: true,
                    duration_ms: 1200,
                    failure_reason: None,
                    unexpected_errors: vec![],
                    screenshots: vec![],
                    artifact_dir: None,
                }],
            }],
        );
        let junit = dir.path().join("report.xml");
        let json = dir.path().join("report.json");
        write_junit_xml(&report, &junit).unwrap();
        write_json_report(&report, &json).unwrap();
        let xml = std::fs::read_to_string(&junit).unwrap();
        assert!(xml.contains("testsuite name=\"fabric.example_e2e\""));
        assert!(xml.contains("testcase classname=\"fabric.example_e2e\" name=\"smoke_case\""));
    }
}
