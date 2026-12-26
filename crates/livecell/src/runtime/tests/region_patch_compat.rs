//! 滚动升级跨版本脚本过滤回归：锁死长连接导航不丢组件脚本、旧页导航退回整页加载、旧页事件保留未加载的新组件脚本。

use crate::protocol::{ClientKind, ClientMessage, ComponentCall, PROTOCOL_VERSION};
use crate::runtime::MountedPage;
use crate::{
    ComponentEvent, Effect, EventCtx, LiveComponent, LivecellRuntime, RenderCtx, RenderSsr, Script,
    Viewer, view,
};
use serde_json::json;

struct ScriptNavListPage {
    open_picker: bool,
}

impl LiveComponent for ScriptNavListPage {
    fn scripts(&self) -> Vec<Script> {
        let mut scripts =
            vec![crate::script!(file: "assets/kxed-sdui-components.js").before_alpine()];
        if self.open_picker {
            scripts.push(crate::script!(file: "assets/kxed-form-widgets.js").before_alpine());
        }
        scripts
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        match event.target.as_str() {
            "go_edit" => ctx.navigate("/nav-edit"),
            "open_picker" => self.open_picker = true,
            _ => {}
        }
        Ok(())
    }

    fn render<'a>(&'a self, _ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        let open = self.open_picker;
        view! {
            <div data-livecell-key="list-root">
                @if open {
                    <div data-livecell-key="picker">"picker"</div>
                }
            </div>
        }
    }
}

struct ScriptNavEditPage;

impl LiveComponent for ScriptNavEditPage {
    fn scripts(&self) -> Vec<Script> {
        vec![crate::script!(file: "assets/kxed-form-widgets.js").before_alpine()]
    }

    fn render<'a>(&'a self, _ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        view! { <div data-livecell-key="edit-root">"edit"</div> }
    }
}

fn call_msg(mounted: &MountedPage, method: &str, rev: u64) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: rev,
        event_id: format!("{method}-{rev}"),
        kind: ClientKind::Event,
        target: method.to_owned(),
        payload: json!({}),
        updates: vec![],
        calls: vec![ComponentCall {
            method: method.to_owned(),
            params: vec![json!({})],
            metadata: json!({}),
        }],
        last_applied_seq: None,
    }
}

fn connect_msg(mounted: &MountedPage, payload: serde_json::Value) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "connect-0".to_owned(),
        kind: ClientKind::Connect,
        target: "connect".to_owned(),
        payload,
        updates: vec![],
        calls: vec![],
        last_applied_seq: None,
    }
}

fn has_script(assets: &[crate::AssetDescriptor], needle: &str) -> bool {
    assets.iter().any(|d| match d {
        crate::AssetDescriptor::Script { key, .. } => key.contains(needle),
        _ => false,
    })
}

#[tokio::test]
async fn ws_connect_navigation_preserves_before_alpine_scripts() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/nav-list", || ScriptNavListPage { open_picker: false })
        .unwrap();
    runtime.page("/nav-edit", || ScriptNavEditPage).unwrap();
    let viewer = Viewer::anonymous();

    // 1) 长连接声明 region_patch 后，ClientKind::Navigate 跳转到需要 form-widgets 的页面，回执必须携带该脚本。
    let m1 = runtime
        .mount("/nav-list", None, viewer.clone())
        .await
        .unwrap();
    runtime
        .connect(
            connect_msg(&m1, json!({ "ack": true, "region_patch": true })),
            &viewer,
        )
        .await
        .unwrap();
    let mut nav = call_msg(&m1, "/nav-edit", 0);
    nav.kind = ClientKind::Navigate;
    nav.calls.clear();
    let res1 = runtime.handle(nav, &viewer).await.unwrap();
    assert!(
        res1.effects
            .iter()
            .any(|e| matches!(e, Effect::Navigate { url } if url == "/nav-edit")),
        "capable WS navigate must emit Effect::Navigate, got {:?}",
        res1.effects
    );
    assert!(
        has_script(&res1.assets, "kxed-form-widgets.js"),
        "capable WS navigate response must include kxed-form-widgets.js, got {:?}",
        res1.assets
    );

    // 2) 长连接声明 region_patch 后，事件内 ctx.navigate 跳转到 /nav-edit，回执同样必须携带该脚本。
    let m2 = runtime
        .mount("/nav-list", None, viewer.clone())
        .await
        .unwrap();
    runtime
        .connect(
            connect_msg(&m2, json!({ "ack": true, "region_patch": true })),
            &viewer,
        )
        .await
        .unwrap();
    let res2 = runtime
        .handle(call_msg(&m2, "go_edit", 0), &viewer)
        .await
        .unwrap();
    assert!(
        res2.effects
            .iter()
            .any(|e| matches!(e, Effect::Navigate { url } if url == "/nav-edit")),
        "capable WS event navigate must emit Effect::Navigate, got {:?}",
        res2.effects
    );
    assert!(
        has_script(&res2.assets, "kxed-form-widgets.js"),
        "capable WS event navigate response must include kxed-form-widgets.js, got {:?}",
        res2.assets
    );
}

#[tokio::test]
async fn legacy_navigation_redirects_and_event_keeps_unloaded_before_alpine() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/nav-list", || ScriptNavListPage { open_picker: false })
        .unwrap();
    runtime.page("/nav-edit", || ScriptNavEditPage).unwrap();
    let viewer = Viewer::anonymous();

    // 1) 无能力头的旧页面跳到带 BeforeAlpine 脚本的编辑页，必须回 Effect::Redirect 整页加载。
    let m1 = runtime
        .mount("/nav-list", None, viewer.clone())
        .await
        .unwrap();
    let mut nav = call_msg(&m1, "/nav-edit", 0);
    nav.kind = ClientKind::Navigate;
    nav.calls.clear();
    let res1 = crate::with_region_patch_cap(false, runtime.handle(nav, &viewer))
        .await
        .unwrap();
    assert!(
        res1.effects
            .iter()
            .any(|e| matches!(e, Effect::Redirect { url } if url == "/nav-edit")),
        "legacy navigate to page with BeforeAlpine scripts must fallback to Effect::Redirect, got {:?}",
        res1.effects
    );

    // 2) 旧页面事件首次打开带未装过的组件脚本（如 form-widgets）的弹窗：
    // 不得下发新 hash 的 BeforeAlpine 脚本（旧浏览器会抛错无反应），不得替换主页面 DOM（保护半填内容），
    // 且必须通过 livecell-notifications 下发可见「页面版本已更新」刷新提示。
    let m2 = runtime
        .mount("/nav-list", None, viewer.clone())
        .await
        .unwrap();
    let res2 = crate::with_region_patch_cap(
        false,
        runtime.handle(call_msg(&m2, "open_picker", 0), &viewer),
    )
    .await
    .unwrap();
    assert!(
        !has_script(&res2.assets, "kxed-sdui-components.js")
            && !has_script(&res2.assets, "kxed-form-widgets.js"),
        "legacy client must NOT receive unloaded BeforeAlpine script that would fail hash check, got {:?}",
        res2.assets
    );
    assert!(
        !res2.effects.iter().any(|e| matches!(
            e,
            Effect::Morph { target, .. } | Effect::Patch { target, .. } if target == &m2.page
        )),
        "legacy client must NOT morph main page into broken widget or wipe half-filled form, got {:?}",
        res2.effects
    );
    assert!(
        res2.effects.iter().any(|e| matches!(
            e,
            Effect::Morph { target, html }
                if target == "livecell-notifications"
                    && (html.contains("页面版本已更新") || html.contains("Page updated"))
        )),
        "legacy client must receive visible version-update notification, got {:?}",
        res2.effects
    );
}
