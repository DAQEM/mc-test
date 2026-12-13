use anyhow::{bail, Context, Result};
use mc_test_protocol::ReadySignal;
use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

use crate::watcher::detect_fatal_line;

const MAX_RETAINED_LOG_LINES: usize = 5000;

#[derive(Debug, Clone)]
pub enum StartupOutcome {
    Ready(ReadySignal),
    Fatal { reason: String, tail: Vec<String> },
    Exited { code: Option<i32>, tail: Vec<String> },
}

/// Manages a JVM (or Gradle -> JVM) child process inside its own Unix process group (`setsid`)
/// so every descendant is guaranteed to be killed on teardown or drop.
pub struct ManagedProcess {
    label: String,
    pid: Option<i32>,
    child: Option<Child>,
    logs: Arc<Mutex<VecDeque<String>>>,
    ready_rx: Option<oneshot::Receiver<ReadySignal>>,
    fatal_rx: Option<oneshot::Receiver<String>>,
}

impl ManagedProcess {
    pub fn spawn(
        label: impl Into<String>,
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &[(String, String)],
        echo_logs: bool,
    ) -> Result<Self> {
        let label = label.into();
        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        for (k, v) in env {
            cmd.env(k, v);
        }

        // Put child in its own session / process group so killpg terminates Gradle + forked JVM cleanly.
        #[cfg(unix)]
        unsafe {
            cmd.pre_exec(|| {
                nix::unistd::setsid().map_err(std::io::Error::from)?;
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn [{label}]: {} {:?}", program.display(), args))?;
        let pid = child.id().map(|id| id as i32);

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let logs = Arc::new(Mutex::new(VecDeque::with_capacity(512)));
        let (ready_tx, ready_rx) = oneshot::channel();
        let (fatal_tx, fatal_rx) = oneshot::channel();

        let ready_slot = Arc::new(Mutex::new(Some(ready_tx)));
        let fatal_slot = Arc::new(Mutex::new(Some(fatal_tx)));

        if let Some(out) = stdout {
            spawn_reader(
                label.clone(),
                "stdout",
                out,
                Arc::clone(&logs),
                Arc::clone(&ready_slot),
                Arc::clone(&fatal_slot),
                echo_logs,
            );
        }
        if let Some(err) = stderr {
            spawn_reader(
                label.clone(),
                "stderr",
                err,
                Arc::clone(&logs),
                Arc::clone(&ready_slot),
                Arc::clone(&fatal_slot),
                echo_logs,
            );
        }

        Ok(Self {
            label,
            pid,
            child: Some(child),
            logs,
            ready_rx: Some(ready_rx),
            fatal_rx: Some(fatal_rx),
        })
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// Waits for `[MC_TEST_READY]`, aborting immediately on fatal crash signature, process exit, or timeout.
    pub async fn wait_until_ready(&mut self, timeout: Duration) -> Result<ReadySignal> {
        let mut ready_rx = self
            .ready_rx
            .take()
            .ok_or_else(|| anyhow::anyhow!("wait_until_ready already called for {}", self.label))?;
        let mut fatal_rx = self.fatal_rx.take();

        let child = self
            .child
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Process {} already stopped", self.label))?;

        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);

        loop {
            tokio::select! {
                res = &mut ready_rx => {
                    match res {
                        Ok(signal) => return Ok(signal),
                        Err(_) => {
                            let tail = self.tail_logs(60).join("\n");
                            bail!("[{}] Output stream closed before [MC_TEST_READY]. Last logs:\n{}", self.label, tail);
                        }
                    }
                }
                fatal = async {
                    match fatal_rx.as_mut() {
                        Some(rx) => rx.await.ok(),
                        None => std::future::pending().await,
                    }
                } => {
                    if let Some(reason) = fatal {
                        // Brief grace period to capture trailing stacktrace lines before killing.
                        tokio::time::sleep(Duration::from_millis(400)).await;
                        self.terminate_group();
                        let tail = self.tail_logs(80).join("\n");
                        bail!("[{}] Fail-fast detected fatal error ({reason}). Recent logs:\n{tail}", self.label);
                    } else {
                        fatal_rx = None;
                    }
                }
                status = child.wait() => {
                    let code = status.ok().and_then(|s| s.code());
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    let tail = self.tail_logs(80).join("\n");
                    bail!("[{}] Process exited prematurely (code={code:?}) before [MC_TEST_READY]. Recent logs:\n{tail}", self.label);
                }
                _ = &mut deadline => {
                    self.terminate_group();
                    let tail = self.tail_logs(80).join("\n");
                    bail!("[{}] Timed out after {}s waiting for [MC_TEST_READY]. Recent logs:\n{tail}", self.label, timeout.as_secs());
                }
            }
        }
    }

    /// Waits for clean process exit up to `grace`, then force-kills the process group.
    pub async fn wait_exit_or_kill(&mut self, grace: Duration) {
        if let Some(child) = self.child.as_mut() {
            match tokio::time::timeout(grace, child.wait()).await {
                Ok(Ok(status)) => {
                    debug!("[{}] Exited cleanly with {status}", self.label);
                    self.child = None;
                    self.pid = None;
                    return;
                }
                Ok(Err(err)) => {
                    warn!("[{}] Error awaiting exit: {err}", self.label);
                }
                Err(_) => {
                    warn!(
                        "[{}] Did not exit within {}s after shutdown; killing process group",
                        self.label,
                        grace.as_secs()
                    );
                }
            }
        }
        self.terminate_group();
    }

    pub fn terminate_group(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            use nix::sys::signal::{killpg, Signal};
            use nix::unistd::Pid;
            let pgid = Pid::from_raw(pid);
            let _ = killpg(pgid, Signal::SIGTERM);
            std::thread::sleep(Duration::from_millis(250));
            let _ = killpg(pgid, Signal::SIGKILL);
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
        }
        self.pid = None;
    }

    pub fn all_logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn tail_logs(&self, n: usize) -> Vec<String> {
        self.logs
            .lock()
            .map(|g| {
                let start = g.len().saturating_sub(n);
                g.iter().skip(start).cloned().collect()
            })
            .unwrap_or_default()
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        self.terminate_group();
    }
}

fn spawn_reader<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    label: String,
    stream_name: &'static str,
    reader: R,
    logs: Arc<Mutex<VecDeque<String>>>,
    ready_slot: Arc<Mutex<Option<oneshot::Sender<ReadySignal>>>>,
    fatal_slot: Arc<Mutex<Option<oneshot::Sender<String>>>>,
    echo_logs: bool,
) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if echo_logs {
                info!("[{label}:{stream_name}] {line}");
            } else {
                debug!("[{label}:{stream_name}] {line}");
            }

            if let Ok(mut guard) = logs.lock() {
                if guard.len() >= MAX_RETAINED_LOG_LINES {
                    guard.pop_front();
                }
                guard.push_back(line.clone());
            }

            if let Some(parsed) = ReadySignal::parse_line(&line) {
                match parsed {
                    Ok(sig) => {
                        if let Ok(mut guard) = ready_slot.lock() {
                            if let Some(tx) = guard.take() {
                                let _ = tx.send(sig);
                            }
                        }
                    }
                    Err(e) => {
                        warn!("[{label}] Failed to parse [MC_TEST_READY] payload: {e} (line: {line})");
                    }
                }
            }

            // Only trigger fail-fast before ready is received
            let still_starting = ready_slot.lock().map(|g| g.is_some()).unwrap_or(false);
            if still_starting {
                if let Some(pattern) = detect_fatal_line(&line) {
                    if let Ok(mut guard) = fatal_slot.lock() {
                        if let Some(tx) = guard.take() {
                            let _ = tx.send(format!("{pattern}: {line}"));
                        }
                    }
                }
            }
        }
    });
}
