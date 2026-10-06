//! Panel 合同的共用夹具；各场景的用例按授权撤销、裁决、注册、导航、语言等分文件。

mod concurrency;
mod decisions;
mod i18n;
mod navigation;
mod registration;
mod revocation;
mod teardown;
mod theme;

use super::{Panel, PanelAccess, PanelFuture};
use kxed_livecell_sdui::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellRuntime,
    MountContext, QueryContext, RenderContext, Viewer,
};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Default)]
struct Access(AtomicBool);

impl PanelAccess for Access {
    fn allows<'a>(&'a self, _: &'a str, viewer: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        let allowed = self.0.load(Ordering::SeqCst) && viewer.subject() == Some("alice");
        Box::pin(async move { Ok(allowed) })
    }
}

/// 前 N 次授权返回 `Err`，模拟会话存储超时，之后放行。
struct Flaky(AtomicUsize);

impl PanelAccess for Flaky {
    fn allows<'a>(&'a self, _: &'a str, _: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        let failing = self
            .0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        Box::pin(async move {
            if failing {
                Err("Session store timed out".to_string())
            } else {
                Ok(true)
            }
        })
    }
}

struct Counter {
    calls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

impl LiveComponent for Counter {
    fn mount<'a>(&'a mut self, _: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _: ComponentEvent,
        _: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn query<'a>(
        &'a self,
        _: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        let value = self.calls.fetch_add(1, Ordering::SeqCst);
        context.return_value(json!(value));
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _: RenderContext<'_>) -> Html {
        Html::text("Protected workbench")
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.drops.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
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
