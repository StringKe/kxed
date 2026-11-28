//! S22 browser runtime：headless Chrome 经 DevTools 打开 Livecell 计数器页，测首连耗时、runtime.js 体积、click 到 morph 落到 DOM 的延迟与 morph 本身耗时，同一页面内对 axum WebSocket echo 的 64B 往返作传输对照。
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
    let probe = format!(
        "({})({EVENTS}, {WARMUP}, {})",
        include_str!("probe.js"),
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
        wait_for_page(&mut browser, &session).await?;
        let result = tokio::time::timeout(PROBE_LIMIT, browser.evaluate(&session, &probe))
            .await
            .map_err(|_| format!("load {load}: probe timed out"))??;
        let errors = result["errors"].as_array().cloned().unwrap_or_default();
        if !errors.is_empty() {
            return Err(format!("load {load}: livecell:error {errors:?}"));
        }
        clicks.extend(samples(&result["clicks"], EVENTS, "clicks")?);
        echoes.extend(samples(&result["echoes"], EVENTS, "echoes")?);
        morphs.extend(samples(&result["morphs"], EVENTS, "morphs")?);
        loads.push(json!({
            "connected_ms": result["connectedMs"],
            "dom_content_loaded_ms": result["domContentLoadedMs"],
            "runtime": result["runtime"],
        }));
    }
    let version = browser.version.clone();
    browser.close().await?;
    servers.stop().await?;
    let click = quantiles(&mut clicks);
    Ok(json!({
        "surface": "S22", "browser": version, "loads": loads, "events_per_load": EVENTS, "warmup": WARMUP,
        "click_to_dom_ms": click, "morph_work_ms": quantiles(&mut morphs), "echo_ms": quantiles(&mut echoes),
    }))
}

/// `Page.navigate` 在新文档就绪前返回；轮询到目标路径且 readyState 为 complete 才注入探针，否则会在前序文档里求值。
async fn wait_for_page(browser: &mut cdp::Browser, session: &str) -> Result<(), String> {
    let deadline = Instant::now() + PAGE_LIMIT;
    loop {
        let ready = browser
            .evaluate(
                session,
                &format!(
                    "location.pathname === {} && document.readyState === 'complete'",
                    json!(server::PAGE_PATH)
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
                server::PAGE_PATH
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
