//! `<app> doctor --url <URL>` 入口自检：编排 HTTP、WebSocket 101、Origin/Host 与代理头探测，并渲染表格或 JSON 报告。

mod classify;
pub(crate) mod client;
mod sse;

#[cfg(test)]
pub(crate) use classify::evaluate_proxy_headers;
#[cfg(test)]
pub(crate) use sse::evaluate_sse_stream;

use super::BuiltinOutcome;
use crate::app::cli::exit::{SUCCESS, UNAVAILABLE};
use crate::AppErr;
use classify::{evaluate_http, evaluate_origin_host, evaluate_ws_upgrade};
use client::{send_request, ProbeTarget};
use kxed_core::command::{usage_error, Cell, Output, Table};
use serde_json::{json, Value};
use std::time::Duration;

pub(crate) const DEFAULT_WS_PATH: &str = "/_livecell";
pub(crate) const DEFAULT_SSE_PATH: &str = "/_livecell/stream";
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

const PASS: &str = "PASS";
const FAIL: &str = "FAIL";
const INGRESS: &str = "ingress";
const WS_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const CROSS_SITE_ORIGIN: &str = "https://invalid.kxed-doctor.invalid";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    Cdn,
    Proxy,
    App,
    Network,
}

impl Layer {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cdn => "cdn",
            Self::Proxy => "proxy",
            Self::App => "app",
            Self::Network => "network",
        }
    }

    fn label_zh(self) -> &'static str {
        match self {
            Self::Cdn => "CDN 边缘层",
            Self::Proxy => "反向代理层",
            Self::App => "应用层",
            Self::Network => "网络/TLS 层",
        }
    }
}

pub(crate) struct IngressCheck {
    pub(crate) name: &'static str,
    pub(crate) status: &'static str,
    pub(crate) layer: Option<Layer>,
    pub(crate) reason: String,
    pub(crate) remediation: Option<String>,
}

impl IngressCheck {
    pub(crate) fn pass(name: &'static str, reason: impl Into<String>) -> Self {
        Self {
            name,
            status: PASS,
            layer: None,
            reason: reason.into(),
            remediation: None,
        }
    }

    pub(crate) fn fail(
        name: &'static str,
        layer: Layer,
        reason: impl Into<String>,
        remediation: impl Into<String>,
    ) -> Self {
        Self {
            name,
            status: FAIL,
            layer: Some(layer),
            reason: reason.into(),
            remediation: Some(remediation.into()),
        }
    }

    fn display_reason(&self) -> String {
        let prefix = self
            .layer
            .map(|l| format!("[{}] ", l.label_zh()))
            .unwrap_or_default();
        match &self.remediation {
            Some(hint) => format!("{prefix}{} (hint: {hint})", self.reason),
            None => format!("{prefix}{}", self.reason),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "kind": INGRESS,
            "status": self.status,
            "layer": self.layer.map(Layer::as_str),
            "reason": self.reason,
            "remediation": self.remediation,
        })
    }
}

pub(crate) async fn run_ingress_doctor(
    raw_url: &str,
    ws_path: Option<&str>,
    sse_path: Option<&str>,
    origin_override: Option<&str>,
    timeout: Duration,
    json_mode: bool,
) -> Result<BuiltinOutcome, AppErr> {
    let target = ProbeTarget::parse(raw_url).map_err(usage_error)?;
    let ws_path = ws_path.unwrap_or(DEFAULT_WS_PATH);
    if !ws_path.starts_with('/') {
        return Err(usage_error(format!(
            "--ws-path must start with `/`: {ws_path:?}"
        )));
    }
    let sse_path = sse_path.unwrap_or(DEFAULT_SSE_PATH);
    if !sse_path.starts_with('/') {
        return Err(usage_error(format!(
            "--sse-path must start with `/`: {sse_path:?}"
        )));
    }
    let expected_origin = origin_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| target.default_origin());

    let http_res = send_request(&target, &target.path, &[], timeout).await;
    let http_check = evaluate_http(&target, &http_res);

    let ws_headers = ws_upgrade_headers(&expected_origin, "same-origin");
    let ws_res = send_request(&target, ws_path, &ws_headers, timeout).await;
    let ws_check = evaluate_ws_upgrade(ws_path, &ws_res);

    let cross_headers = ws_upgrade_headers(CROSS_SITE_ORIGIN, "cross-site");
    let cross_res = send_request(&target, ws_path, &cross_headers, timeout).await;
    let origin_check = evaluate_origin_host(&target, &expected_origin, &ws_res, &cross_res);

    let sse_headers = sse_probe_headers(&expected_origin);
    let sse_res = send_request(&target, sse_path, &sse_headers, timeout).await;
    let sse_check = sse::evaluate_sse_stream(sse_path, &sse_res);

    let proxy_check = classify::evaluate_proxy_headers(&target, &http_res);

    let checks = vec![http_check, ws_check, origin_check, sse_check, proxy_check];
    Ok(render_outcome(
        &target, ws_path, sse_path, checks, json_mode,
    ))
}

fn sse_probe_headers(origin: &str) -> [(&'static str, &str); 4] {
    [
        ("Accept", "text/event-stream"),
        ("Cache-Control", "no-cache"),
        ("Origin", origin),
        ("X-Livecell-Probe", "1"),
    ]
}

fn ws_upgrade_headers<'a>(origin: &'a str, sec_fetch_site: &'a str) -> [(&'a str, &'a str); 6] {
    [
        ("Origin", origin),
        ("Sec-Fetch-Site", sec_fetch_site),
        ("Connection", "Upgrade"),
        ("Upgrade", "websocket"),
        ("Sec-WebSocket-Version", "13"),
        ("Sec-WebSocket-Key", WS_KEY),
    ]
}

fn render_outcome(
    target: &ProbeTarget,
    ws_path: &str,
    sse_path: &str,
    checks: Vec<IngressCheck>,
    json_mode: bool,
) -> BuiltinOutcome {
    let passed = checks.iter().all(|c| c.status == PASS);
    let output = if json_mode {
        let rows: Vec<Value> = checks.iter().map(IngressCheck::to_json).collect();
        Output::Value(json!({
            "status": if passed { PASS } else { FAIL },
            "target": format!("{}://{}{}", target.scheme, target.authority, target.path),
            "ws_path": ws_path,
            "sse_path": sse_path,
            "checks": rows,
        }))
    } else {
        let mut table = Table::new(["check", "kind", "status", "reason"]);
        for check in checks {
            table.push([
                Cell::from(check.name),
                Cell::from(INGRESS),
                Cell::from(check.status),
                Cell::from(check.display_reason()),
            ]);
        }
        Output::Table(table)
    };
    BuiltinOutcome::with_code(output, if passed { SUCCESS } else { UNAVAILABLE })
}
