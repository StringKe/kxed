//! 生成在 `atDocumentStart` 阶段注入子 WebView 的闭包隔离冻结脚本（`window.$kxedSubApp`）。

use crate::subapp::{SafeAreaInsets, SubAppMetadata};
use serde_json::json;

pub struct SubAppBridgeScript;

impl SubAppBridgeScript {
    pub fn generate(
        meta: &SubAppMetadata,
        safe_area: &SafeAreaInsets,
        transport_expr: &str,
    ) -> String {
        let app_id = serde_json::to_string(&meta.app_id).unwrap_or_else(|_| "\"\"".to_owned());
        let version = serde_json::to_string(&meta.version).unwrap_or_else(|_| "\"\"".to_owned());
        let caps: Vec<&str> = meta.capabilities.iter().map(String::as_str).collect();
        let caps_json = serde_json::to_string(&caps).unwrap_or_else(|_| "[]".to_owned());
        let area_json = serde_json::to_string(&json!({
            "top": safe_area.top,
            "right": safe_area.right,
            "bottom": safe_area.bottom,
            "left": safe_area.left,
        }))
        .unwrap_or_else(|_| "{\"top\":0,\"right\":0,\"bottom\":0,\"left\":0}".to_owned());

        format!(
            r#"(function () {{
  "use strict";
  if (Object.prototype.hasOwnProperty.call(window, "$kxedSubApp")) return;
  var appId = {app_id};
  var version = {version};
  var capabilities = Object.freeze({caps_json});
  var safeArea = Object.freeze({area_json});
  var listeners = new Set();
  var pending = new Map();
  var seq = 0;
  var sendRaw = {transport_expr};
  function dispatchSubMessage(msg) {{
    if (!msg || typeof msg !== "object") return;
    if (msg.type === "lifecycle") {{
      listeners.forEach(function (fn) {{ try {{ fn(msg); }} catch (_) {{}} }});
      return;
    }}
    var entry = pending.get(msg.callId);
    if (!entry) return;
    pending.delete(msg.callId);
    if (msg.type === "resolve") entry.resolve(msg.result);
    else entry.reject(msg.error || {{ status: 500, error: "subapp_ipc_failed" }});
  }}
  var bridge = Object.freeze({{
    appId: appId,
    version: version,
    capabilities: capabilities,
    safeArea: safeArea,
    call: function (name, input, options) {{
      var callId = "sub-" + (++seq);
      return new Promise(function (resolve, reject) {{
        pending.set(callId, {{ resolve: resolve, reject: reject }});
        try {{
          sendRaw({{
            type: "sub_call",
            callId: callId,
            appId: appId,
            name: String(name || ""),
            input: input === undefined ? null : input,
            idempotencyKey: options && options.idempotencyKey ? String(options.idempotencyKey) : null,
            confirmation: options && options.confirmation ? String(options.confirmation) : null
          }});
        }} catch (err) {{
          pending.delete(callId);
          reject(err);
        }}
      }});
    }},
    requestPayment: function (order) {{
      return bridge.call("sub.payment.request", order);
    }},
    onLifecycle: function (fn) {{
      if (typeof fn !== "function") return function () {{}};
      listeners.add(fn);
      return function () {{ listeners.delete(fn); }};
    }},
    __dispatch: dispatchSubMessage
  }});
  Object.defineProperty(window, "$kxedSubApp", {{
    value: bridge,
    writable: false,
    configurable: false,
    enumerable: true
  }});
}})();"#
        )
    }
}
