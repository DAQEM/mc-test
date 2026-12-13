use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use mc_test_protocol::{
    AuditMixinsResult, ClientWaitTicksResult, DrainErrorsParams, DrainErrorsResult, HelloResult,
    IncomingMessage, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse, OkResult,
    ServerWaitTicksResult, WaitTicksParams,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, warn};

/// Async WebSocket JSON-RPC 2.0 client connected to a running `mc-test-agent`.
#[derive(Clone)]
pub struct RpcClient {
    next_id: Arc<AtomicU64>,
    outbound_tx: mpsc::UnboundedSender<String>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>>,
    events_tx: broadcast::Sender<JsonRpcNotification>,
    received_events: Arc<Mutex<Vec<JsonRpcNotification>>>,
    default_timeout: Duration,
}

impl RpcClient {
    pub async fn connect(port: u16, token: &str) -> Result<Self> {
        let url = format!("ws://127.0.0.1:{port}/rpc");
        let mut request = url
            .as_str()
            .into_client_request()
            .context("Failed to build WebSocket upgrade request")?;
        if !token.is_empty() {
            let header = HeaderValue::from_str(&format!("Bearer {token}"))
                .context("Invalid RPC bearer token")?;
            request.headers_mut().insert("Authorization", header);
        }

        let (ws_stream, _) = tokio_tungstenite::connect_async(request)
            .await
            .with_context(|| format!("Failed to connect WebSocket RPC to {url}"))?;

        let (mut write, mut read) = ws_stream.split();
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<String>();
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (events_tx, _) = broadcast::channel(256);
        let received_events: Arc<Mutex<Vec<JsonRpcNotification>>> =
            Arc::new(Mutex::new(Vec::new()));

        // Writer task
        tokio::spawn(async move {
            while let Some(payload) = outbound_rx.recv().await {
                if let Err(err) = write.send(Message::Text(payload.into())).await {
                    debug!("RPC WebSocket writer closed: {err}");
                    break;
                }
            }
            let _ = write.close().await;
        });

        // Reader task
        let pending_reader = Arc::clone(&pending);
        let events_tx_reader = events_tx.clone();
        let received_events_reader = Arc::clone(&received_events);
        tokio::spawn(async move {
            while let Some(frame) = read.next().await {
                match frame {
                    Ok(Message::Text(text)) => match IncomingMessage::parse(text.as_str()) {
                        Ok(IncomingMessage::Response(resp)) => {
                            if let Some(mc_test_protocol::RpcId::Number(id)) = &resp.id {
                                if let Some(tx) =
                                    pending_reader.lock().ok().and_then(|mut m| m.remove(id))
                                {
                                    let _ = tx.send(resp);
                                }
                            }
                        }
                        Ok(IncomingMessage::Notification(notif)) => {
                            if let Ok(mut guard) = received_events_reader.lock() {
                                guard.push(notif.clone());
                            }
                            let _ = events_tx_reader.send(notif);
                        }
                        Err(e) => {
                            warn!("Failed to parse incoming JSON-RPC frame: {e} ({text})");
                        }
                    },
                    Ok(Message::Close(_)) => break,
                    Ok(_) => {}
                    Err(e) => {
                        debug!("RPC WebSocket reader ended: {e}");
                        break;
                    }
                }
            }
            // Fail any remaining in-flight RPCs on disconnect
            if let Ok(mut guard) = pending_reader.lock() {
                guard.clear();
            }
        });

        Ok(Self {
            next_id: Arc::new(AtomicU64::new(1)),
            outbound_tx,
            pending,
            events_tx,
            received_events,
            default_timeout: Duration::from_secs(60),
        })
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<JsonRpcNotification> {
        self.events_tx.subscribe()
    }

    pub fn recent_events(&self) -> Vec<JsonRpcNotification> {
        self.received_events
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub async fn call_raw(&self, method: &str, params: Value) -> Result<Value> {
        self.call_raw_timeout(method, params, self.default_timeout)
            .await
    }

    pub async fn call_raw_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = JsonRpcRequest::new(id, method, params);
        let encoded = serde_json::to_string(&req)?;

        let (tx, rx) = oneshot::channel();
        {
            let mut guard = self
                .pending
                .lock()
                .map_err(|_| anyhow!("RPC pending map poisoned"))?;
            guard.insert(id, tx);
        }

        if self.outbound_tx.send(encoded).is_err() {
            let _ = self.pending.lock().map(|mut g| g.remove(&id));
            bail!("RPC connection closed while sending '{method}'");
        }

        let resp = match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => bail!("RPC connection dropped while awaiting response for '{method}'"),
            Err(_) => {
                let _ = self.pending.lock().map(|mut g| g.remove(&id));
                bail!(
                    "RPC call '{method}' timed out after {}s",
                    timeout.as_secs()
                );
            }
        };

        if let Some(err) = resp.error {
            let data_str = err
                .data
                .as_ref()
                .map(|d| format!("\n{d}"))
                .unwrap_or_default();
            bail!(
                "RPC '{method}' failed (code {}): {}{data_str}",
                err.code,
                err.message
            );
        }

        Ok(resp.result.unwrap_or(Value::Null))
    }

    pub async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R> {
        let val = serde_json::to_value(params)?;
        let res = self.call_raw(method, val).await?;
        serde_json::from_value(res)
            .with_context(|| format!("Failed to deserialize response for '{method}'"))
    }

    pub async fn hello(&self) -> Result<HelloResult> {
        self.call("system.hello", &json!({})).await
    }

    pub async fn audit_mixins(&self) -> Result<AuditMixinsResult> {
        self.call("system.audit_mixins", &json!({})).await
    }

    pub async fn drain_errors(&self, clear: bool) -> Result<DrainErrorsResult> {
        self.call("system.drain_errors", &DrainErrorsParams { clear })
            .await
    }

    pub async fn shutdown(&self) -> Result<OkResult> {
        self.call("system.shutdown", &json!({})).await
    }

    pub async fn server_wait_ticks(&self, ticks: u32) -> Result<ServerWaitTicksResult> {
        self.call("server.wait_ticks", &WaitTicksParams { ticks })
            .await
    }

    pub async fn client_wait_ticks(&self, ticks: u32) -> Result<ClientWaitTicksResult> {
        self.call("client.wait_ticks", &WaitTicksParams { ticks })
            .await
    }
}
