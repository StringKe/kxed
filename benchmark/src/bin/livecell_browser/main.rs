//! S22 在 Livecell 计数器页测首连、脚本体积和点击延迟，在独立同源页测 axum 64B WebSocket 往返，在表单页核对实际加载量。
//! 用法 `kxed-livecell-browser`；`KXED_BROWSER_CHROME` 指定浏览器可执行文件。

mod cdp;
mod server;

use kxed::serde_json::{json, Value};
use std::time::{Duration, Instant};

const LOADS: usize = 3;
const WARMUP: usize = 50;
const EVENTS: usize = 1_000;
const PAGE_LIMIT: Duration = Duration::from_secs(10);
const PROBE_LIMIT: Duration = Duration::from_secs(120);

fn main() {
    kxed_bench::require_release_build();
    kxed_bench::init_app_logging();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("kxed-livecell-browser runtime: {error}");
            std::process::exit(2);
        }
    };
    match runtime.block_on(run()) {
        Ok(report) => {
            println!("BROWSER_SURFACE {report}");
            if report["form"]["withinBudget"] != true {
                eprintln!("BROWSER_FAIL form assets exceed the S22 byte budget");
                std::process::exit(1);
            }
            println!("BROWSER PASS");
        }
        Err(error) => {
            println!("BROWSER_FAIL {error}");
            std::process::exit(1);
        }
    }
}

async fn run() -> Result<Value, String> {
    let servers = server::Servers::start().await?;
    let mut browser = cdp::Browser::launch().await?;
    let session = browser.open_page().await?;
    browser
        .call(
            Some(&session),
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": include_str!("boot.js") }),
        )
        .await?;
    let page_url = format!("http://{}{}", servers.livecell, server::PAGE_PATH);
    let probe = format!("({})({EVENTS}, {WARMUP})", include_str!("probe.js"));
    let echo_url = format!("http://{}/echo-probe", servers.echo);
    let echo_probe = format!(
        "({})({EVENTS}, {WARMUP}, {})",
        include_str!("echo.js"),
        json!(format!("ws://{}/echo", servers.echo))
    );
    let mut loads = Vec::with_capacity(LOADS);
    let mut clicks = Vec::with_capacity(LOADS * EVENTS);
    let mut echoes = Vec::with_capacity(LOADS * EVENTS);
    let mut morphs = Vec::with_capacity(LOADS * EVENTS);
    for load in 0..LOADS {
        browser
            .call(Some(&session), "Page.navigate", json!({ "url": page_url }))
            .await?;
        wait_for_page(&mut browser, &session, server::PAGE_PATH).await?;
        let result = tokio::time::timeout(PROBE_LIMIT, browser.evaluate(&session, &probe))
            .await
            .map_err(|_| format!("load {load}: probe timed out"))??;
        let errors = result["errors"].as_array().cloned().unwrap_or_default();
        if !errors.is_empty() {
            return Err(format!("load {load}: livecell:error {errors:?}"));
        }
        clicks.extend(samples(&result["clicks"], EVENTS, "clicks")?);
        browser
            .call(Some(&session), "Page.navigate", json!({"url":echo_url}))
            .await?;
        wait_for_page(&mut browser, &session, "/echo-probe").await?;
        let echo = tokio::time::timeout(PROBE_LIMIT, browser.evaluate(&session, &echo_probe))
            .await
            .map_err(|_| format!("load {load}: echo timed out"))??;
        echoes.extend(samples(&echo, EVENTS, "echoes")?);
        morphs.extend(samples(&result["morphs"], EVENTS, "morphs")?);
        loads.push(json!({
            "connected_ms": result["connectedMs"],
            "dom_content_loaded_ms": result["domContentLoadedMs"],
            "runtime": result["runtime"],
        }));
    }
    let form_url = format!("http://{}{}", servers.livecell, server::FORM_PATH);
    browser
        .call(Some(&session), "Page.navigate", json!({"url":form_url}))
        .await?;
    wait_for_page(&mut browser, &session, server::FORM_PATH).await?;
    let form = browser.evaluate(&session, include_str!("form.js")).await?;
    if form["complete"] != true {
        return Err(format!("form runtime assets were not registered: {form}"));
    }
    let version = browser.version.clone();
    browser.close().await?;
    servers.stop().await?;
    let click = quantiles(&mut clicks);
    Ok(json!({
        "surface": "S22", "browser": version, "loads": loads, "events_per_load": EVENTS, "warmup": WARMUP,
        "form": form,
        "click_to_dom_ms": click, "morph_work_ms": quantiles(&mut morphs), "echo_ms": quantiles(&mut echoes),
    }))
}

/// `Page.navigate` 在新文档就绪前返回；轮询到目标路径且 readyState 为 complete 才注入探针，否则会在前序文档里求值。
async fn wait_for_page(
    browser: &mut cdp::Browser,
    session: &str,
    path: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + PAGE_LIMIT;
    loop {
        let ready = browser
            .evaluate(
                session,
                &format!(
                    "location.pathname === {} && document.readyState === 'complete'",
                    json!(path)
                ),
            )
            .await
            .unwrap_or(Value::Bool(false));
        if ready == Value::Bool(true) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{} did not finish loading within {PAGE_LIMIT:?}",
                path
            ));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn samples(value: &Value, expected: usize, name: &str) -> Result<Vec<f64>, String> {
    let values: Vec<f64> = value
        .as_array()
        .ok_or_else(|| format!("probe omitted {name}"))?
        .iter()
        .filter_map(Value::as_f64)
        .collect();
    if values.len() != expected {
        return Err(format!(
            "probe returned {} {name}, expected {expected}",
            values.len()
        ));
    }
    Ok(values)
}

fn quantiles(values: &mut [f64]) -> Value {
    values.sort_by(f64::total_cmp);
    let at = |q: f64| {
        values
            .get(((values.len() as f64 * q).ceil() as usize).saturating_sub(1))
            .copied()
            .unwrap_or_default()
    };
    json!({ "count": values.len(), "p50": at(0.5), "p99": at(0.99), "p999": at(0.999), "max": at(1.0) })
}
