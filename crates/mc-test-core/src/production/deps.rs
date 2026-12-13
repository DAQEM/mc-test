use anyhow::{bail, Context, Result};
use mc_test_protocol::Loader;
use reqwest::Client;
use std::path::{Path, PathBuf};
use tracing::{debug, info};

use crate::paths::cache_root;

pub const DEFAULT_MAVEN_REPOS: &[&str] = &[
    "https://maven.daqem.com/releases",
    "https://maven.fabricmc.net",
    "https://maven.neoforged.net/releases",
    "https://api.modrinth.com/maven",
    "https://repo1.maven.org/maven2",
];

#[derive(Debug, Clone)]
pub struct MavenCoord {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub classifier: Option<String>,
    pub extension: String,
}

impl MavenCoord {
    /// Parses `group:artifact:version[:classifier][@ext]`.
    pub fn parse(spec: &str) -> Option<Self> {
        let (base, ext) = match spec.split_once('@') {
            Some((b, e)) => (b, e.to_string()),
            None => (spec, "jar".to_string()),
        };
        let parts: Vec<&str> = base.split(':').collect();
        if parts.len() < 3 || parts.len() > 4 {
            return None;
        }
        // Reject Windows drive letters or filesystem paths containing slashes
        if parts[0].contains('/') || parts[0].contains('\\') || parts[1].contains('/') {
            return None;
        }
        Some(Self {
            group: parts[0].to_string(),
            artifact: parts[1].to_string(),
            version: parts[2].to_string(),
            classifier: parts.get(3).map(|s| s.to_string()),
            extension: ext,
        })
    }

    pub fn filename(&self) -> String {
        match &self.classifier {
            Some(c) if !c.is_empty() => format!("{}-{}-{c}.{}", self.artifact, self.version, self.extension),
            _ => format!("{}-{}.{}", self.artifact, self.version, self.extension),
        }
    }

    pub fn relative_path(&self) -> String {
        let group_path = self.group.replace('.', "/");
        format!(
            "{group_path}/{}/{}/{}",
            self.artifact,
            self.version,
            self.filename()
        )
    }
}

/// Resolves a mod dependency spec (either a local path/glob or a Maven coordinate) to one or more `.jar` paths.
pub async fn resolve_mod_dependency(
    http: &Client,
    spec: &str,
    base_dir: &Path,
    extra_maven_repos: &[String],
) -> Result<Vec<PathBuf>> {
    // 1. Check direct local path (absolute or relative to base_dir)
    let direct = if Path::new(spec).is_absolute() {
        PathBuf::from(spec)
    } else {
        base_dir.join(spec)
    };
    if direct.is_file() {
        return Ok(vec![direct]);
    }

    // 2. Check Maven coordinate
    if let Some(coord) = MavenCoord::parse(spec) {
        let jar = resolve_maven_artifact(http, &coord, extra_maven_repos).await?;
        return Ok(vec![jar]);
    }

    bail!("Could not resolve mod dependency '{spec}' as a local jar or Maven coordinate")
}

/// Resolves a Maven artifact checking:
/// 1. `~/.cache/mc-test/mods/<rel_path>`
/// 2. `~/.m2/repository/<rel_path>` (`mavenLocal`)
/// 3. `~/.gradle/caches/modules-2/files-2.1/<group>/<artifact>/<version>/*/<filename>`
/// 4. Remote Maven repositories (`extra_maven_repos` + `DEFAULT_MAVEN_REPOS`)
pub async fn resolve_maven_artifact(
    http: &Client,
    coord: &MavenCoord,
    extra_maven_repos: &[String],
) -> Result<PathBuf> {
    let rel = coord.relative_path();
    let cached = cache_root().join("mods").join(&rel);
    if cached.is_file() {
        debug!("Resolved {} from mc-test cache", coord.filename());
        return Ok(cached);
    }

    if let Some(home) = dirs::home_dir() {
        let m2 = home.join(".m2").join("repository").join(&rel);
        if m2.is_file() {
            debug!("Resolved {} from mavenLocal", coord.filename());
            return Ok(m2);
        }

        // Check Gradle module cache for instant zero-network hit
        let gradle_ver_dir = home
            .join(".gradle/caches/modules-2/files-2.1")
            .join(&coord.group)
            .join(&coord.artifact)
            .join(&coord.version);
        if gradle_ver_dir.is_dir() {
            let fname = coord.filename();
            if let Ok(entries) = std::fs::read_dir(&gradle_ver_dir) {
                for entry in entries.flatten() {
                    let candidate = entry.path().join(&fname);
                    if candidate.is_file() {
                        debug!("Resolved {} from local Gradle cache", fname);
                        return Ok(candidate);
                    }
                }
            }
        }
    }

    let mut repos: Vec<&str> = extra_maven_repos.iter().map(|s| s.as_str()).collect();
    repos.extend(DEFAULT_MAVEN_REPOS.iter().copied());

    let mut errors = Vec::new();
    for repo in repos {
        let url = format!("{}/{}", repo.trim_end_matches('/'), rel);
        match http.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => {
                let bytes = resp.bytes().await?;
                if let Some(parent) = cached.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&cached, &bytes)
                    .with_context(|| format!("Failed to cache {}", cached.display()))?;
                info!("Downloaded {} from {repo}", coord.filename());
                return Ok(cached);
            }
            Ok(resp) => {
                errors.push(format!("{url} -> HTTP {}", resp.status()));
            }
            Err(e) => {
                errors.push(format!("{url} -> {e}"));
            }
        }
    }

    bail!(
        "Failed to resolve Maven artifact {}:{}:{} from any repository:\n  {}",
        coord.group,
        coord.artifact,
        coord.version,
        errors.join("\n  ")
    )
}

/// Auto-discovers built mod jars in `<repo>/<loader>/build/libs/` (and optionally `<repo>/testmod-<loader>/build/libs/`).
pub fn discover_target_mod_jars(
    repo_dir: &Path,
    loader: Loader,
    explicit_jar: Option<&str>,
    include_testmod: bool,
) -> Result<Vec<PathBuf>> {
    let mut jars = Vec::new();
    if let Some(explicit) = explicit_jar {
        let p = if Path::new(explicit).is_absolute() {
            PathBuf::from(explicit)
        } else {
            repo_dir.join(explicit)
        };
        if !p.is_file() {
            bail!("Configured production mod jar does not exist: {}", p.display());
        }
        jars.push(p);
    } else {
        let main_libs = repo_dir.join(loader.to_string()).join("build/libs");
        if let Some(jar) = find_primary_jar(&main_libs) {
            jars.push(jar);
        }
    }

    if include_testmod {
        let testmod_libs = repo_dir
            .join(format!("testmod-{loader}"))
            .join("build/libs");
        if let Some(jar) = find_primary_jar(&testmod_libs) {
            if !jars.contains(&jar) {
                jars.push(jar);
            }
        }
    }

    if jars.is_empty() {
        bail!(
            "No built {loader} mod jars found in {}/{loader}/build/libs (run `./gradlew build` first or specify explicit jar path)",
            repo_dir.display()
        );
    }
    Ok(jars)
}

fn find_primary_jar(libs_dir: &Path) -> Option<PathBuf> {
    if !libs_dir.is_dir() {
        return None;
    }
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(libs_dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            name.ends_with(".jar")
                && !name.ends_with("-sources.jar")
                && !name.ends_with("-dev.jar")
                && !name.ends_with("-javadoc.jar")
                && !name.ends_with("-all.jar")
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_maven_coordinates() {
        let c = MavenCoord::parse("com.daqem.knot:knot-fabric:22.2.10").unwrap();
        assert_eq!(c.relative_path(), "com/daqem/knot/knot-fabric/22.2.10/knot-fabric-22.2.10.jar");

        let c2 = MavenCoord::parse("org.lwjgl:lwjgl:3.3.6:natives-linux").unwrap();
        assert_eq!(c2.filename(), "lwjgl-3.3.6-natives-linux.jar");

        assert!(MavenCoord::parse("/abs/path/mod.jar").is_none());
    }
}
