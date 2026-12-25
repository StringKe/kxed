//! 零中间层双向 IPC 通道：定义 `window.__kxed_ipc__` 注入脚本与 Rust 侧异步分发器（256 帧背压 / 32 帧 ack / 499 取消）。

use crate::capability::HostCapabilityRegistry;
use kxed_client_core::ota::OtaManager;
use kxed_client_core::{ClientHost, Source, rejection};
use kxed_core::AppErr;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcInbound {
    Call {
        #[serde(rename = "callId")]
        call_id: String,
        name: String,
        #[serde(default)]
        input: Value,
        #[serde(default, rename = "idempotencyKey")]
        idempotency_key: Option<String>,
        #[serde(default)]
        confirmation: Option<String>,
        #[serde(default)]
        stream: bool,
    },
    Cancel {
        #[serde(rename = "callId")]
        call_id: String,
    },
    Ack {
        #[serde(rename = "callId")]
        call_id: String,
        n: u32,
    },
    SubCall {
        #[serde(rename = "callId")]
        call_id: String,
        #[serde(rename = "appId")]
        app_id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    OtaNotifyReady {
        #[serde(rename = "callId")]
        call_id: String,
    },
    Capability {
        #[serde(rename = "callId")]
        call_id: String,
        capability: String,
        action: String,
        #[serde(default)]
        payload: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcOutbound {
    Resolve {
        #[serde(rename = "callId")]
        call_id: String,
        result: Value,
    },
    Reject {
        #[serde(rename = "callId")]
        call_id: String,
        error: Value,
    },
    Frame {
        #[serde(rename = "callId")]
        call_id: String,
        frame: Value,
    },
}

impl IpcOutbound {
    pub fn to_dispatch_script(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_else(|_| "null".to_owned());
        format!("window.__kxed_ipc__ && window.__kxed_ipc__.__dispatch({json});")
    }
}

/// 生成主壳 `atDocumentStart` 注入的双向通道 `window.__kxed_ipc__`。
/// 暴露 `postMessage`/`send`/`subscribe`/`onMessage`/`__dispatch`，同时以闭包 + `Object.freeze` 防篡改。
pub fn bridge_init_script(platform_send_expr: &str) -> String {
    format!(
        r#"(function () {{
  "use strict";
  if (Object.prototype.hasOwnProperty.call(window, "__kxed_ipc__")) return;
  var listeners = new Set();
  var sendNative = {platform_send_expr};
  function post(msg) {{
    var payload = typeof msg === "string" ? msg : JSON.stringify(msg);
    sendNative(payload);
  }}
  function subscribe(fn) {{
    if (typeof fn !== "function") return function () {{}};
    listeners.add(fn);
    return function () {{ listeners.delete(fn); }};
  }}
  function dispatch(msg) {{
    listeners.forEach(function (fn) {{ try {{ fn(msg); }} catch (_) {{}} }});
  }}
  var ipc = Object.freeze({{
    postMessage: post,
    send: post,
    subscribe: subscribe,
    onMessage: subscribe,
    __dispatch: dispatch
  }});
  Object.defineProperty(window, "__kxed_ipc__", {{
    value: ipc,
    writable: false,
    configurable: false,
    enumerable: true
  }});
}})();"#
    )
}

#[derive(Clone)]
pub struct IpcDispatcher {
    host: ClientHost,
    ota: Option<Arc<OtaManager>>,
    capabilities: HostCapabilityRegistry,
}

impl IpcDispatcher {
    pub fn new(
        host: ClientHost,
        ota: Option<Arc<OtaManager>>,
        capabilities: HostCapabilityRegistry,
    ) -> Self {
        Self {
            host,
            ota,
            capabilities,
        }
    }

    pub fn host(&self) -> &ClientHost {
        &self.host
    }

    pub async fn dispatch_raw(
        &self,
        label: &str,
        origin: &str,
        raw_json: &str,
        sink: Arc<dyn Fn(IpcOutbound) -> bool + Send + Sync>,
    ) {
        let msg: IpcInbound = match serde_json::from_str(raw_json) {
            Ok(msg) => msg,
            Err(err) => {
                let _ = sink(IpcOutbound::Reject {
                    call_id: String::new(),
                    error: rejection(AppErr::bad_request(format!("invalid ipc message: {err}"))),
                });
                return;
            }
        };
        self.dispatch(label, origin, msg, sink).await;
    }

    pub async fn dispatch(
        &self,
        label: &str,
        origin: &str,
        msg: IpcInbound,
        sink: Arc<dyn Fn(IpcOutbound) -> bool + Send + Sync>,
    ) {
        let source = Source { label, origin };
        match msg {
            IpcInbound::Cancel { call_id } => {
                self.host.cancel(label, &call_id);
            }
            IpcInbound::Ack { call_id, n } => {
                self.host.ack(label, &call_id, n);
            }
            IpcInbound::SubCall { call_id, .. } => {
                // 主壳 IPC 通道禁止伪造子应用路由请求，子应用必须走独立隔离通道。
                let _ = sink(IpcOutbound::Reject {
                    call_id,
                    error: rejection(AppErr::forbidden().with_code("subapp_channel_isolated")),
                });
            }
            IpcInbound::OtaNotifyReady { call_id } => {
                if let Err(err) = self.host.admit(&source) {
                    let _ = sink(IpcOutbound::Reject {
                        call_id,
                        error: rejection(err),
                    });
                    return;
                }
                if let Some(ota) = &self.ota {
                    if let Err(err) = ota.notify_ready() {
                        let _ = sink(IpcOutbound::Reject {
                            call_id,
                            error: rejection(AppErr::internal(err.to_string())),
                        });
                        return;
                    }
                }
                let _ = sink(IpcOutbound::Resolve {
                    call_id,
                    result: json!({ "ok": true }),
                });
            }
            IpcInbound::Capability {
                call_id,
                capability,
                action,
                payload,
            } => {
                if let Err(err) = self.host.admit(&source) {
                    let _ = sink(IpcOutbound::Reject {
                        call_id,
                        error: rejection(err),
                    });
                    return;
                }
                match self
                    .capabilities
                    .invoke(&capability, &action, payload)
                    .await
                {
                    Ok(result) => {
                        let _ = sink(IpcOutbound::Resolve { call_id, result });
                    }
                    Err(err) => {
                        let _ = sink(IpcOutbound::Reject {
                            call_id,
                            error: rejection(err),
                        });
                    }
                }
            }
            IpcInbound::Call {
                call_id,
                name,
                input,
                idempotency_key,
                confirmation,
                stream,
            } => {
                if stream {
                    let cid = call_id.clone();
                    let sink_clone = sink.clone();
                    let frame_sink = move |frame: Value| {
                        sink_clone(IpcOutbound::Frame {
                            call_id: cid.clone(),
                            frame,
                        })
                    };
                    let _ = self
                        .host
                        .run_confirmed(
                            &source,
                            &name,
                            input,
                            &call_id,
                            idempotency_key.as_deref(),
                            confirmation.as_deref(),
                            Some(frame_sink),
                        )
                        .await;
                } else {
                    match self
                        .host
                        .run_confirmed(
                            &source,
                            &name,
                            input,
                            &call_id,
                            idempotency_key.as_deref(),
                            confirmation.as_deref(),
                            None::<fn(Value) -> bool>,
                        )
                        .await
                    {
                        Ok(result) => {
                            let _ = sink(IpcOutbound::Resolve { call_id, result });
                        }
                        Err(error) => {
                            let _ = sink(IpcOutbound::Reject { call_id, error });
                        }
                    }
                }
            }
        }
    }
}
