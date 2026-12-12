//! `PanelAccess::profile` 是 Panel 内展示资料的唯一来源：顶栏条目与内层组件读同一份，取失败时降级为空资料。

use crate::fly::panel::{Panel, PanelAccess};
use crate::sdui::{
    LiveComponent, LiveResult, LivecellRuntime, MountCtx, RenderCtx, RenderSink, Viewer,
    ViewerProfile,
};
use std::sync::{Arc, Mutex};

struct Profiles {
    available: bool,
}

impl PanelAccess for Profiles {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }

    async fn profile(&self, _: &Viewer) -> Result<ViewerProfile, String> {
        if !self.available {
            return Err("Account store timed out".to_string());
        }
        Ok(ViewerProfile {
            display_name: Some("Ada".to_string()),
            ..ViewerProfile::default()
        })
    }
}

fn shown(profile: &ViewerProfile) -> &str {
    profile.display_name.as_deref().unwrap_or("-")
}

struct Greeter {
    mounted: Arc<Mutex<Option<String>>>,
}

impl LiveComponent for Greeter {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        *self.mounted.lock().unwrap() = Some(shown(ctx.viewer_profile()).to_string());
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf
            .push_escaped(&format!("page:{}", shown(ctx.viewer_profile())));
    }
}

async fn open(available: bool) -> (String, Option<String>) {
    let mounted = Arc::new(Mutex::new(None));
    let runtime = LivecellRuntime::default();
    let seen = mounted.clone();
    Panel::new("admin", "/admin", Arc::new(Profiles { available }))
        .topbar_item(|_, topbar, sink| {
            let profile = topbar.profile();
            sink.buf
                .push_escaped(&format!("topbar:{}", shown(profile)));
        })
        .page("work", "Workbench", move || Greeter {
            mounted: seen.clone(),
        })
        .register(&runtime)
        .unwrap();
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("ada"))
        .await
        .unwrap();
    let html = page.html;
    let mounted = mounted.lock().unwrap().clone();
    (html, mounted)
}

#[tokio::test]
async fn topbar_items_and_inner_components_read_the_same_panel_profile() {
    let (html, mounted) = open(true).await;
    assert!(html.contains("topbar:Ada"), "{html}");
    assert!(html.contains("page:Ada"), "{html}");
    assert_eq!(mounted.as_deref(), Some("Ada"));
}

#[tokio::test]
async fn a_failed_profile_lookup_renders_the_page_with_an_empty_profile() {
    let (html, mounted) = open(false).await;
    assert!(html.contains("topbar:-"), "{html}");
    assert!(html.contains("page:-"), "{html}");
    assert_eq!(mounted.as_deref(), Some("-"));
}
