use anyhow::{anyhow, bail, Context, Result};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tracing::{debug, info};

use crate::paths::{cache_root, runtime_cache_dir};

const PISTON_MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const MOJANG_RESOURCES_BASE: &str = "https://resources.download.minecraft.net";

#[derive(Debug, Clone)]
pub struct VanillaClientAssets {
    pub version_json: Value,
    pub client_jar: PathBuf,
    pub libraries: Vec<PathBuf>,
    pub natives_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub asset_index_id: String,
    pub main_class: String,
}

#[derive(Debug, Deserialize)]
struct VersionManifest {
    versions: Vec<VersionEntry>,
}

#[derive(Debug, Deserialize)]
struct VersionEntry {
    id: String,
    url: String,
}

pub fn shared_libraries_dir() -> PathBuf {
    cache_root().join("runtimes").join("libraries")
}

pub fn shared_assets_dir() -> PathBuf {
    cache_root().join("runtimes").join("assets")
}

/// Downloads and caches Mojang's `<mc_version>.json` metadata from Piston Meta.
pub async fn ensure_version_json(http: &Client, mc_version: &str) -> Result<Value> {
    let dir = runtime_cache_dir(mc_version).join("mojang");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{mc_version}.json"));
    if path.is_file() {
        let raw = std::fs::read_to_string(&path)?;
        return Ok(serde_json::from_str(&raw)?);
    }

    info!("Fetching Mojang Piston manifest for Minecraft {mc_version}...");
    let manifest: VersionManifest = http
        .get(PISTON_MANIFEST_URL)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let entry = manifest
        .versions
        .into_iter()
        .find(|v| v.id == mc_version)
        .ok_or_else(|| anyhow!("Minecraft version '{mc_version}' not found in Mojang Piston manifest"))?;

    let raw = http
        .get(&entry.url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    std::fs::write(&path, &raw)?;
    Ok(serde_json::from_str(&raw)?)
}

/// Ensures vanilla client jar, Linux libraries, extracted native `.so`s, and assets are cached.
pub async fn ensure_vanilla_client_runtime(
    http: &Client,
    mc_version: &str,
) -> Result<VanillaClientAssets> {
    let version_json = ensure_version_json(http, mc_version).await?;
    let mojang_dir = runtime_cache_dir(mc_version).join("mojang");
    let natives_dir = runtime_cache_dir(mc_version).join("natives");
    let libs_dir = shared_libraries_dir();
    let assets_dir = shared_assets_dir();
    std::fs::create_dir_all(&mojang_dir)?;
    std::fs::create_dir_all(&natives_dir)?;
    std::fs::create_dir_all(&libs_dir)?;
    std::fs::create_dir_all(assets_dir.join("indexes"))?;
    std::fs::create_dir_all(assets_dir.join("objects"))?;

    // 1. Download client.jar
    let client_dl = version_json
        .pointer("/downloads/client")
        .ok_or_else(|| anyhow!("Missing downloads.client in {mc_version}.json"))?;
    let client_url = client_dl["url"].as_str().ok_or_else(|| anyhow!("Missing client url"))?;
    let client_sha1 = client_dl["sha1"].as_str();
    let client_jar = mojang_dir.join(format!("client-{mc_version}.jar"));
    download_verified(http, client_url, &client_jar, client_sha1).await?;

    // 2. Download vanilla libraries + extract Linux natives
    let libs_arr = version_json["libraries"]
        .as_array()
        .ok_or_else(|| anyhow!("Missing libraries array in {mc_version}.json"))?;

    let mut download_jobs: Vec<(String, PathBuf, Option<String>, bool)> = Vec::new();
    let mut classpath_libs: Vec<PathBuf> = Vec::new();
    let mut native_jars: Vec<PathBuf> = Vec::new();

    for lib in libs_arr {
        if !rules_allow_linux(lib.get("rules")) {
            continue;
        }
        let lib_name = lib["name"].as_str().unwrap_or("");
        let is_linux_native_jar = lib_name.contains(":natives-linux");
        if is_linux_native_jar && !arch_matches_native_name(lib_name) {
            continue;
        }

        if let Some(artifact) = lib.pointer("/downloads/artifact") {
            if let (Some(url), Some(rel)) = (artifact["url"].as_str(), artifact["path"].as_str()) {
                let dest = libs_dir.join(rel);
                let sha1 = artifact["sha1"].as_str().map(|s| s.to_string());
                download_jobs.push((url.to_string(), dest.clone(), sha1, is_linux_native_jar));
                classpath_libs.push(dest.clone());
                if is_linux_native_jar {
                    native_jars.push(dest);
                }
            }
        }

        if let Some(classifier_key) = lib.pointer("/natives/linux").and_then(|v| v.as_str()) {
            let key = classifier_key.replace("${arch}", "64");
            if let Some(cls) = lib
                .pointer(&format!("/downloads/classifiers/{key}"))
            {
                if let (Some(url), Some(rel)) = (cls["url"].as_str(), cls["path"].as_str()) {
                    let dest = libs_dir.join(rel);
                    let sha1 = cls["sha1"].as_str().map(|s| s.to_string());
                    download_jobs.push((url.to_string(), dest.clone(), sha1, true));
                    native_jars.push(dest);
                }
            }
        }
    }

    run_parallel_downloads(http, download_jobs).await?;

    // Extract native .so files once
    let natives_marker = natives_dir.join(".extracted");
    if !natives_marker.exists() {
        for njar in &native_jars {
            extract_linux_natives(njar, &natives_dir)?;
        }
        std::fs::write(&natives_marker, "ok\n")?;
    }

    // 3. Download asset index & non-sound assets (or full assets if MC_TEST_FULL_ASSETS=1)
    let asset_index = version_json
        .get("assetIndex")
        .ok_or_else(|| anyhow!("Missing assetIndex in {mc_version}.json"))?;
    let asset_index_id = asset_index["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing assetIndex.id"))?
        .to_string();
    let asset_index_url = asset_index["url"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing assetIndex.url"))?;
    let asset_index_sha1 = asset_index["sha1"].as_str();
    let index_path = assets_dir.join("indexes").join(format!("{asset_index_id}.json"));
    download_verified(http, asset_index_url, &index_path, asset_index_sha1).await?;

    let full_assets = std::env::var("MC_TEST_FULL_ASSETS").ok().as_deref() == Some("1");
    let index_json: Value = serde_json::from_str(&std::fs::read_to_string(&index_path)?)?;
    if let Some(objects) = index_json.get("objects").and_then(|v| v.as_object()) {
        let mut asset_jobs = Vec::new();
        for (key, meta) in objects {
            if !full_assets && key.starts_with("minecraft/sounds/") {
                continue;
            }
            if let Some(hash) = meta.get("hash").and_then(|v| v.as_str()) {
                if hash.len() >= 2 {
                    let prefix = &hash[..2];
                    let dest = assets_dir.join("objects").join(prefix).join(hash);
                    if !dest.is_file() {
                        let url = format!("{MOJANG_RESOURCES_BASE}/{prefix}/{hash}");
                        asset_jobs.push((url, dest, Some(hash.to_string()), false));
                    }
                }
            }
        }
        if !asset_jobs.is_empty() {
            info!("Downloading {} Minecraft {mc_version} asset objects...", asset_jobs.len());
            run_parallel_downloads(http, asset_jobs).await?;
        }
    }

    let main_class = version_json["mainClass"]
        .as_str()
        .unwrap_or("net.minecraft.client.main.Main")
        .to_string();

    Ok(VanillaClientAssets {
        version_json,
        client_jar,
        libraries: classpath_libs,
        natives_dir,
        assets_dir,
        asset_index_id,
        main_class,
    })
}

pub async fn download_verified(
    http: &Client,
    url: &str,
    dest: &Path,
    expected_sha1: Option<&str>,
) -> Result<()> {
    if dest.is_file() {
        if let Some(sha) = expected_sha1 {
            if file_sha1_matches(dest, sha).unwrap_or(false) {
                return Ok(());
            }
        } else {
            return Ok(());
        }
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    debug!("Downloading {url} -> {}", dest.display());
    let bytes = http
        .get(url)
        .send()
        .await
        .with_context(|| format!("GET {url} failed"))?
        .error_for_status()
        .with_context(|| format!("HTTP error for {url}"))?
        .bytes()
        .await?;

    if let Some(expected) = expected_sha1 {
        let actual = hex::encode(Sha1::digest(&bytes));
        if !actual.eq_ignore_ascii_case(expected) {
            bail!("SHA1 mismatch for {url}: expected {expected}, got {actual}");
        }
    }

    let tmp = dest.with_extension("part");
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

async fn run_parallel_downloads(
    http: &Client,
    jobs: Vec<(String, PathBuf, Option<String>, bool)>,
) -> Result<()> {
    let sem = Arc::new(Semaphore::new(16));
    let mut handles = Vec::with_capacity(jobs.len());
    for (url, dest, sha1, _is_native) in jobs {
        let permit = sem.clone().acquire_owned().await?;
        let http = http.clone();
        handles.push(tokio::spawn(async move {
            let _permit = permit;
            download_verified(&http, &url, &dest, sha1.as_deref()).await
        }));
    }
    for h in handles {
        h.await??;
    }
    Ok(())
}

fn file_sha1_matches(path: &Path, expected: &str) -> Result<bool> {
    let bytes = std::fs::read(path)?;
    let actual = hex::encode(Sha1::digest(&bytes));
    Ok(actual.eq_ignore_ascii_case(expected))
}

pub fn rules_allow_linux(rules: Option<&Value>) -> bool {
    let Some(arr) = rules.and_then(|v| v.as_array()) else {
        return true;
    };
    if arr.is_empty() {
        return true;
    }
    let arch = current_mojang_arch();
    let mut allowed = false;
    for rule in arr {
        let action = rule["action"].as_str().unwrap_or("allow");
        let mut matches = true;
        if let Some(os) = rule.get("os") {
            if let Some(name) = os.get("name").and_then(|v| v.as_str()) {
                if name != "linux" {
                    matches = false;
                }
            }
            if let Some(os_arch) = os.get("arch").and_then(|v| v.as_str()) {
                if os_arch != arch {
                    matches = false;
                }
            }
        }
        if rule.get("features").is_some() {
            // Skip feature-gated rules (demo, custom resolution, quick play, etc.)
            matches = false;
        }
        if matches {
            allowed = action == "allow";
        }
    }
    allowed
}

fn current_mojang_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn arch_matches_native_name(name: &str) -> bool {
    let arch = std::env::consts::ARCH;
    if name.contains("arm64") || name.contains("aarch64") {
        arch == "aarch64"
    } else if name.contains("arm32") || name.contains("riscv") || name.contains("ppc64") {
        false
    } else {
        arch == "x86_64"
    }
}

fn extract_linux_natives(jar_path: &Path, out_dir: &Path) -> Result<()> {
    let file = std::fs::File::open(jar_path)
        .with_context(|| format!("Failed to open native jar {}", jar_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if entry.is_dir() || name.starts_with("META-INF/") {
            continue;
        }
        if !(name.ends_with(".so") || name.contains(".so.")) {
            continue;
        }
        let fname = Path::new(&name)
            .file_name()
            .ok_or_else(|| anyhow!("Invalid zip entry {name}"))?;
        let dest = out_dir.join(fname);
        if !dest.exists() {
            let mut out = std::fs::File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

/// Computes standard Minecraft offline-mode UUIDv3 (`OfflinePlayer:<username>`) formatted with hyphens.
pub fn offline_player_uuid(username: &str) -> String {
    let mut h = md5_offline(format!("OfflinePlayer:{username}").as_bytes());
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], h[8], h[9], h[10], h[11], h[12], h[13], h[14], h[15]
    )
}

/// Deterministic 16-byte hash for offline client `--uuid` (server assigns canonical offline UUID anyway).
fn md5_offline(input: &[u8]) -> [u8; 16] {
    let digest = Sha1::digest(input);
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// Substitutes `${key}` placeholders in Minecraft launch argument templates.
pub fn substitute_args(template: &str, vars: &HashMap<&str, String>) -> String {
    let mut s = template.to_string();
    for (k, v) in vars {
        s = s.replace(&format!("${{{k}}}"), v);
    }
    s
}
