use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

use crate::doctor::{find_lavapipe_icd, which_in_path};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuBackend {
    #[default]
    Auto,
    Opengl,
    Vulkan,
}

#[derive(Debug, Clone)]
pub struct DisplayConfig {
    pub headed: bool,
    pub backend: GpuBackend,
    pub width: u32,
    pub height: u32,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            headed: false,
            backend: GpuBackend::Auto,
            width: 1280,
            height: 720,
        }
    }
}

/// Manages a virtual Xvfb display + Mesa Lavapipe/LLVMpipe software rendering environment
/// (or passes through the active desktop display when `--headed` is requested).
pub struct DisplaySession {
    env_vars: Vec<(String, String)>,
    xvfb: Option<Child>,
    display_num: Option<u32>,
}

impl DisplaySession {
    pub fn acquire(cfg: &DisplayConfig) -> Result<Self> {
        let mut env_vars = Vec::new();
        let has_desktop_x11 = std::env::var("DISPLAY").ok().filter(|v| !v.is_empty()).is_some();
        let has_desktop_wayland = std::env::var("WAYLAND_DISPLAY")
            .ok()
            .filter(|v| !v.is_empty())
            .is_some();

        if cfg.headed {
            if !has_desktop_x11 && !has_desktop_wayland {
                bail!("--headed requested, but neither DISPLAY nor WAYLAND_DISPLAY is set");
            }
            // Prefer x11 when DISPLAY is available so SDL3 window resize/input behaves consistently
            if has_desktop_x11 {
                env_vars.push(("SDL_VIDEODRIVER".into(), "x11".into()));
            }
            apply_gpu_backend_env(&mut env_vars, cfg.backend, false);
            return Ok(Self {
                env_vars,
                xvfb: None,
                display_num: None,
            });
        }

        // Headless mode: spawn dedicated Xvfb if available
        if let Some(xvfb_bin) = which_in_path("Xvfb") {
            let (display_num, child) = spawn_xvfb(&xvfb_bin, cfg.width, cfg.height)?;
            info!(
                "Started headless Xvfb :{display_num} ({}x{})",
                cfg.width, cfg.height
            );
            env_vars.push(("DISPLAY".into(), format!(":{display_num}")));
            env_vars.push(("SDL_VIDEODRIVER".into(), "x11".into()));
            // Unset WAYLAND_DISPLAY in child so SDL3 doesn't bypass Xvfb
            env_vars.push(("WAYLAND_DISPLAY".into(), String::new()));
            apply_gpu_backend_env(&mut env_vars, cfg.backend, true);
            return Ok(Self {
                env_vars,
                xvfb: Some(child),
                display_num: Some(display_num),
            });
        }

        if has_desktop_x11 || has_desktop_wayland {
            warn!(
                "Xvfb not found on PATH; falling back to active desktop display (pass --headed to silence or install Xvfb for headless isolation)"
            );
            if has_desktop_x11 {
                env_vars.push(("SDL_VIDEODRIVER".into(), "x11".into()));
            }
            apply_gpu_backend_env(&mut env_vars, cfg.backend, false);
            return Ok(Self {
                env_vars,
                xvfb: None,
                display_num: None,
            });
        }

        bail!(
            "Cannot launch Minecraft client headless: Xvfb is not installed and neither DISPLAY nor WAYLAND_DISPLAY is set.\n\
             Install Xvfb: Fedora: `sudo dnf install xorg-x11-server-Xvfb` | Debian/Ubuntu: `sudo apt install xvfb`"
        )
    }

    pub fn env_vars(&self) -> &[(String, String)] {
        &self.env_vars
    }
}

impl Drop for DisplaySession {
    fn drop(&mut self) {
        if let Some(mut child) = self.xvfb.take() {
            debug!("Stopping Xvfb :{:?}", self.display_num);
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn apply_gpu_backend_env(env: &mut Vec<(String, String)>, backend: GpuBackend, headless_sw: bool) {
    if headless_sw {
        env.push(("LIBGL_ALWAYS_SOFTWARE".into(), "1".into()));
        env.push(("GALLIUM_DRIVER".into(), "llvmpipe".into()));
        env.push(("MESA_GL_VERSION_OVERRIDE".into(), "4.6".into()));
        if let Some(lvp) = find_lavapipe_icd() {
            env.push((
                "VK_ICD_FILENAMES".into(),
                lvp.to_string_lossy().to_string(),
            ));
            env.push((
                "VK_DRIVER_FILES".into(),
                lvp.to_string_lossy().to_string(),
            ));
        }
    }
    match backend {
        GpuBackend::Auto => {}
        GpuBackend::Opengl => {
            // Hint RenderPearl / LWJGL toward OpenGL when explicitly selected
            env.push(("MC_TEST_GPU_BACKEND".into(), "opengl".into()));
            if !headless_sw {
                env.push(("LIBGL_ALWAYS_SOFTWARE".into(), "1".into()));
                env.push(("GALLIUM_DRIVER".into(), "llvmpipe".into()));
            }
        }
        GpuBackend::Vulkan => {
            env.push(("MC_TEST_GPU_BACKEND".into(), "vulkan".into()));
            if let Some(lvp) = find_lavapipe_icd() {
                env.push((
                    "VK_ICD_FILENAMES".into(),
                    lvp.to_string_lossy().to_string(),
                ));
                env.push((
                    "VK_DRIVER_FILES".into(),
                    lvp.to_string_lossy().to_string(),
                ));
            }
        }
    }
}

fn spawn_xvfb(xvfb_bin: &Path, width: u32, height: u32) -> Result<(u32, Child)> {
    for display_num in 99..299 {
        let lock = Path::new("/tmp").join(format!(".X{display_num}-lock"));
        let sock = Path::new("/tmp/.X11-unix").join(format!("X{display_num}"));
        if lock.exists() || sock.exists() {
            continue;
        }

        let mut child = Command::new(xvfb_bin)
            .args([
                format!(":{display_num}"),
                "-screen".to_string(),
                "0".to_string(),
                format!("{width}x{height}x24"),
                "-nolisten".to_string(),
                "tcp".to_string(),
                "+extension".to_string(),
                "GLX".to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Failed to spawn Xvfb :{display_num}"))?;

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                // Race on display number, try next
                break;
            }
            if sock.exists() {
                return Ok((display_num, child));
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        if let Ok(None) = child.try_wait() {
            // Running even if socket path differs on this distro
            return Ok((display_num, child));
        }
    }
    bail!("Failed to allocate a free Xvfb display number in :99..:299")
}
