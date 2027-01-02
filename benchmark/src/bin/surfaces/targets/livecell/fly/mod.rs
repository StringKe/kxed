mod orders;

use super::super::support::{IO_LIMIT, config, text};
use crate::load::{CallFuture, Client, OpenFuture, Outcome, Target};
use kxed::App;
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::{
    Effect, LivecellPlugin, LivecellRuntime, MountedPage, PROTOCOL_VERSION, Viewer,
};
use kxed::serde_json::json;
use orders::{LIST_PATH, OpenPanel, Orders, SORTABLE, STATUSES, TABLE};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

const PAGES_PER_STATUS: u64 = orders::ROWS / STATUSES.len() as u64 / 25;

#[derive(Clone, Copy)]
enum Kind {
    Sort,
    Page,
    Filter,
}

const KINDS: [Kind; 3] = [Kind::Sort, Kind::Page, Kind::Filter];

impl Kind {
    const fn name(self) -> &'static str {
        match self {
            Self::Sort => "sort",
            Self::Page => "page",
            Self::Filter => "filter",
        }
    }
}

#[derive(Default)]
struct Totals {
    events: AtomicU64,
    nanos: AtomicU64,
    bytes: AtomicU64,
}

#[derive(Default)]
struct Stats {
    kinds: [Totals; 3],
    /// 第一个事件开始时的进程资源；之后到 `extras` 为止的缺页与切换除以事件数，与各类耗时同一口径（含预热）。
    started: OnceLock<kxed_bench::resources::Sample>,
}

/// 每条客户端挂载一页 Fly Resource 列表（600 行、5 列、每页 25 行、状态筛选），一次操作依次是排序、翻页、筛选之一。
/// 计时只覆盖服务端：从 `LivecellRuntime::decode_command` 解码开始，到 `handle_decoded`（含查询变化后的导航重挂、整页渲染与回执编码）结束，不含 WebSocket 帧收发，字节是编码后的回执长度。
pub(in crate::targets) async fn setup(mode: String) -> Result<Target, String> {
    if mode != "kxed" {
        return Err(format!("S24 has no mode {mode}"));
    }
    let plugin = LivecellPlugin::new();
    let runtime = plugin.runtime();
    let orders = Orders::seed();
    Panel::new("bench", "/", Arc::new(OpenPanel))
        .resource(orders)
        .register(&runtime)
        .map_err(|error| format!("register Fly panel: {error:?}"))?;
    let running = App::new()
        .config(config(&[])?)
        .plugin(plugin)
        .start()
        .await
        .map_err(text)?;
    let stats = Arc::new(Stats::default());
    let opener = (runtime, stats.clone());
    let open = move || -> OpenFuture {
        let (runtime, stats) = opener.clone();
        Box::pin(async move {
            let viewer = Viewer::anonymous();
            let mounted = tokio::time::timeout(
                IO_LIMIT,
                Box::pin(runtime.mount(LIST_PATH, None, viewer.clone())),
            )
            .await
            .map_err(|_| "Fly list mount timed out".to_string())?
            .map_err(|error| format!("Fly list mount: {error:?}"))?;
            Ok(Box::new(ListClient::new(runtime, viewer, mounted, stats)) as Box<dyn Client>)
        })
    };
    let stop = Box::pin(async move { running.shutdown().await.map_err(text) });
    Ok(Target::new(open, stop).with_extras(move || extras(&stats)))
}

fn extras(stats: &Stats) -> BTreeMap<String, f64> {
    let mut extras = BTreeMap::new();
    let (mut events, mut nanos, mut bytes) = (0, 0, 0);
    for (kind, totals) in KINDS.iter().zip(&stats.kinds) {
        let count = totals.events.load(Ordering::Relaxed);
        if count == 0 {
            continue;
        }
        let kind_nanos = totals.nanos.load(Ordering::Relaxed);
        let kind_bytes = totals.bytes.load(Ordering::Relaxed);
        extras.insert(
            format!("{}_server_us", kind.name()),
            kind_nanos as f64 / count as f64 / 1_000.0,
        );
        extras.insert(
            format!("{}_bytes", kind.name()),
            kind_bytes as f64 / count as f64,
        );
        events += count;
        nanos += kind_nanos;
        bytes += kind_bytes;
    }
    if events > 0 {
        extras.insert(
            "server_us_per_event".to_string(),
            nanos as f64 / events as f64 / 1_000.0,
        );
        extras.insert("bytes_per_event".to_string(), bytes as f64 / events as f64);
        if let (Some(first), Ok(now)) = (stats.started.get(), kxed_bench::resources::capture()) {
            let per = |now: u64, first: u64| now.saturating_sub(first) as f64 / events as f64;
            extras.insert(
                "ru_minflt_per_event".to_string(),
                per(now.minor_faults, first.minor_faults),
            );
            extras.insert(
                "ru_nvcsw_per_event".to_string(),
                per(now.voluntary_switches, first.voluntary_switches),
            );
            extras.insert(
                "ru_nivcsw_per_event".to_string(),
                per(now.involuntary_switches, first.involuntary_switches),
            );
        }
    }
    extras
}

/// 每个事件都改变查询，列表页把新查询写回 URL 并导航到新 page；客户端随回执换用新的 page 凭据。
struct ListClient {
    runtime: LivecellRuntime,
    viewer: Viewer,
    page: String,
    connection: String,
    csrf: String,
    guard: Option<String>,
    revision: u64,
    sequence: u64,
    stats: Arc<Stats>,
}

impl ListClient {
    fn new(
        runtime: LivecellRuntime,
        viewer: Viewer,
        mounted: MountedPage,
        stats: Arc<Stats>,
    ) -> Self {
        Self {
            runtime,
            viewer,
            page: mounted.page,
            connection: mounted.connection,
            csrf: mounted.csrf,
            guard: mounted.guard,
            revision: mounted.revision,
            sequence: 0,
            stats,
        }
    }

    /// 排序轮换列，每次都换到另一列，因而总是升序；翻页避开第 1 页、不越过单个状态筛选后的页数；筛选在三个状态间轮换。
    /// 三者都必然改变查询，回执的导航地址据此带上对应参数。
    fn next(&self) -> (Kind, &'static str, String, String) {
        let kind = KINDS[(self.sequence % 3) as usize];
        let round = self.sequence / 3;
        match kind {
            Kind::Sort => {
                let column = SORTABLE[(round % SORTABLE.len() as u64) as usize];
                (
                    kind,
                    "sort",
                    column.to_string(),
                    format!("{TABLE}_sort={column}"),
                )
            }
            Kind::Page => {
                let page = 2 + round % (PAGES_PER_STATUS - 1);
                (
                    kind,
                    "page",
                    page.to_string(),
                    format!("{TABLE}_page={page}"),
                )
            }
            Kind::Filter => {
                let status = STATUSES[(round % STATUSES.len() as u64) as usize];
                (
                    kind,
                    "f_status",
                    status.to_string(),
                    format!("{TABLE}_f_status={status}"),
                )
            }
        }
    }

    async fn event(&mut self) -> Result<(), String> {
        let (kind, key, value, expected) = self.next();
        self.sequence += 1;
        if self.stats.started.get().is_none()
            && let Ok(now) = kxed_bench::resources::capture()
        {
            let _ = self.stats.started.set(now);
        }
        let mut message = json!({
            "version": PROTOCOL_VERSION,
            "connection": self.connection,
            "page": self.page,
            "csrf": self.csrf,
            "revision": self.revision,
            "event_id": format!("{}-{}", kind.name(), self.sequence),
            "kind": "event",
            "target": "field",
            "payload": {},
            "updates": [{"path": format!("field:$table.{TABLE}.{key}"), "value": value}],
            "calls": [],
        });
        if let Some(guard) = &self.guard {
            message["guard"] = json!(guard);
        }
        let body = message.to_string();
        let started = Instant::now();
        let decoded = self
            .runtime
            .decode_command(body.as_bytes())
            .map_err(|error| format!("decode {}: {error:?}", kind.name()))?;
        let handled = kxed::plugins::livecell::with_region_patch_cap(
            true,
            Box::pin(self.runtime.handle_decoded(decoded, &self.viewer)),
        )
        .await
        .map_err(|error| format!("{} event: {error:?}", kind.name()))?;
        let elapsed = started.elapsed();
        let (response, encoded) = (handled.response, handled.bytes);
        if let Some(error) = &response.error {
            return Err(format!("{} event failed: {error:?}", kind.name()));
        }
        let navigated = response
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Navigate { url } if url.contains(&expected)));
        let rendered = response.effects.iter().any(|effect| match effect {
            Effect::Morph { html, .. } => html.contains("ORD-"),
            Effect::Patch { .. } => {
                std::str::from_utf8(&encoded).is_ok_and(|body| body.contains("ORD-"))
            }
            _ => false,
        });
        if !navigated || !rendered {
            return Err(format!(
                "{} event did not navigate to {expected} with rendered rows: {}",
                kind.name(),
                String::from_utf8_lossy(&encoded)
            ));
        }
        self.page.clone_from(&response.page);
        if let Some(connection) = &response.connection {
            self.connection.clone_from(connection);
        }
        if let Some(csrf) = &response.csrf {
            self.csrf.clone_from(csrf);
        }
        self.revision = response.revision;
        let totals = &self.stats.kinds[kind as usize];
        totals.events.fetch_add(1, Ordering::Relaxed);
        totals
            .nanos
            .fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);
        totals
            .bytes
            .fetch_add(encoded.len() as u64, Ordering::Relaxed);
        Ok(())
    }
}

impl Client for ListClient {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            tokio::time::timeout(IO_LIMIT, self.event())
                .await
                .map_err(|_| "Fly table event timed out".to_string())??;
            Ok(Outcome::Accepted)
        })
    }
}
