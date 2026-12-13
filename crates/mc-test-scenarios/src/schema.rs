use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopologySpec {
    #[serde(default = "default_true")]
    pub server: bool,
    #[serde(default)]
    pub clients: Vec<String>,
}

impl Default for TopologySpec {
    fn default() -> Self {
        Self {
            server: true,
            clients: Vec::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

/// A single YAML step mapping `{ "<action>": <params_object_or_value> }`.
#[derive(Debug, Clone)]
pub struct StepSpec {
    pub action: String,
    pub params: Value,
}

impl<'de> Deserialize<'de> for StepSpec {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let map: BTreeMap<String, Value> = BTreeMap::deserialize(deserializer)?;
        if map.len() != 1 {
            return Err(serde::de::Error::custom(format!(
                "Expected a single-key step mapping, found {} keys: {:?}",
                map.len(),
                map.keys().collect::<Vec<_>>()
            )));
        }
        let (action, params) = map.into_iter().next().unwrap();
        Ok(StepSpec { action, params })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseSpec {
    pub name: String,
    #[serde(default)]
    pub steps: Vec<StepSpec>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScenarioSpec {
    pub name: String,
    #[serde(default)]
    pub topology: TopologySpec,
    #[serde(default)]
    pub setup: Vec<StepSpec>,
    #[serde(default)]
    pub cases: Vec<CaseSpec>,
    #[serde(default)]
    pub teardown: Vec<StepSpec>,
}

impl ScenarioSpec {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read scenario {}", path.display()))?;
        let spec: ScenarioSpec = serde_yaml::from_str(&raw)
            .with_context(|| format!("Failed to parse scenario YAML {}", path.display()))?;
        Ok(spec)
    }
}

/// Discovers all `.yaml` / `.yml` scenario files inside `<suite_dir>/scenarios/`.
pub fn discover_scenarios(suite_dir: &Path) -> Result<Vec<(PathBuf, ScenarioSpec)>> {
    let dir = suite_dir.join("scenarios");
    if !dir.exists() {
        bail!("Scenarios directory does not exist: {}", dir.display());
    }
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .with_context(|| format!("Failed to read {}", dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            matches!(
                p.extension().and_then(|s| s.to_str()),
                Some("yaml") | Some("yml")
            )
        })
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for p in paths {
        let spec = ScenarioSpec::load(&p)?;
        out.push((p, spec));
    }
    Ok(out)
}
