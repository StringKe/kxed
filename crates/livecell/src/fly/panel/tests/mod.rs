//! Panel 合同的共用夹具；各场景的用例按授权撤销、裁决、注册、导航、语言等分文件。

mod account_menu;
mod apps;
mod authorized_page;
mod cluster;
mod concurrency;
mod deadlines;
mod decisions;
mod defaults_and_tz;
mod global_search;
mod hooks;
mod i18n;
mod import;
mod layout;
mod navigation;
mod not_found;
mod notifications;
mod profile;
mod registration;
mod relation;
mod return_context;
mod revocation;
mod teardown;
mod theme;

use super::{Panel, PanelAccess};
use crate::sdui::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellRuntime, MountCtx, QueryCtx,
    RenderCtx, RenderSink, TopicMessage, Viewer,
};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Default)]
struct Access(AtomicBool);

impl PanelAccess for Access {
    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, String> {
        Ok(self.0.load(Ordering::SeqCst) && viewer.subject() == Some("alice"))
    }
}

/// 前 N 次授权返回 `Err`，模拟会话存储超时，之后放行。
struct Flaky(AtomicUsize);

impl PanelAccess for Flaky {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        let mut left = self.0.load(Ordering::SeqCst);
        let failing = loop {
            let Some(next) = left.checked_sub(1) else {
                break false;
            };
            match self
                .0
                .compare_exchange_weak(left, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => break true,
                Err(observed) => left = observed,
            }
        };
        if failing {
            Err("Session store timed out".to_string())
        } else {
            Ok(true)
        }
    }
}

const WORK_TOPIC: &str = "work";

struct Counter {
    calls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

impl LiveComponent for Counter {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe(WORK_TOPIC);
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn info(&mut self, _: &TopicMessage, _: &mut EventCtx<'_>) -> LiveResult {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn query(&self, _: ComponentEvent, ctx: &mut QueryCtx<'_>) -> LiveResult {
        let value = self.calls.fetch_add(1, Ordering::SeqCst);
        ctx.return_value(json!(value));
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("Protected workbench");
    }

    async fn drop_component(&mut self) -> LiveResult {
        self.drops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn counters(
    access: Arc<Access>,
    calls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/t/{tenant}", access)
        .tenant_parameter("tenant")
        .page("work", "Workbench", move || Counter {
            calls: calls.clone(),
            drops: drops.clone(),
        })
        .register(&runtime)
        .unwrap();
    runtime
}
