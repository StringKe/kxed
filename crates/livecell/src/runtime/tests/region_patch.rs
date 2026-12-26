//! 复合多 `view!` 区域增量补丁防退步测试：断言无变化 0 Effect、单字段变更 ≤ 5 KB 且绝不回发整页。

use crate::protocol::{ClientKind, ClientMessage, ComponentCall, PROTOCOL_VERSION};
use crate::runtime::MountedPage;
use crate::{
    ComponentEvent, Effect, EventCtx, LiveComponent, LivecellRuntime, PatchOp, RenderCtx,
    RenderSsr, Viewer, view,
};
use serde_json::json;

struct CompositeAdminPage {
    field_val: String,
    modal_open: bool,
}

impl LiveComponent for CompositeAdminPage {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        match event.target.as_str() {
            "edit_field" => self.field_val = "updated".into(),
            "toggle_modal" => self.modal_open = !self.modal_open,
            "noop" => {}
            _ => {}
        }
        Ok(())
    }

    fn render<'a>(&'a self, _ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        let big_sidebar = "sidebar-nav-item ".repeat(800);
        let field_val = self.field_val.as_str();
        let modal_open = self.modal_open;
        let sidebar = view! { <aside id="kxed-sidebar">{big_sidebar}</aside> };
        let modal = view! {
            <div class="kxed-modal" data-livecell-key="modal:edit">
                @if modal_open {
                    <div role="dialog">"Modal Body"</div>
                }
            </div>
        };
        view! {
            <div class="kxed-shell">
                {sidebar}
                <main id="kxed-main-content">
                    <div data-livecell-key="field:title">
                        <span>{field_val}</span>
                    </div>
                    {modal}
                </main>
            </div>
        }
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

#[tokio::test]
async fn composite_page_emits_region_patch_under_5kb_and_zero_effect_on_noop() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/admin/demo", || CompositeAdminPage {
            field_val: "initial".into(),
            modal_open: false,
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/admin/demo", None, viewer.clone())
        .await
        .unwrap();
    assert!(
        mounted.html.len() > 10_000,
        "page should have large sidebar"
    );

    let noop = runtime
        .handle(call_msg(&mounted, "noop", 0), &viewer)
        .await
        .unwrap();
    assert!(noop.effects.is_empty(), "noop must emit 0 UI effects");

    let edited = runtime
        .handle(call_msg(&mounted, "edit_field", 1), &viewer)
        .await
        .unwrap();
    let Effect::Patch { frame, .. } = &edited.effects[0] else {
        panic!(
            "single field change must emit Effect::Patch, got {:?}",
            edited.effects
        );
    };
    let wire_bytes = serde_json::to_vec(frame).unwrap().len();
    assert!(
        wire_bytes <= 5 * 1024,
        "single field patch must be <= 5 KB, got {wire_bytes}"
    );
    assert!(
        !frame
            .ops
            .iter()
            .any(|op| matches!(op, PatchOp::FullSync { .. }))
    );
    assert!(
        !String::from_utf8_lossy(&serde_json::to_vec(frame).unwrap()).contains("sidebar-nav-item")
    );

    let opened = crate::with_region_patch_cap(
        true,
        runtime.handle(call_msg(&mounted, "toggle_modal", 2), &viewer),
    )
    .await
    .unwrap();
    let Effect::Patch {
        frame: open_frame, ..
    } = &opened.effects[0]
    else {
        panic!(
            "modal open must emit Effect::Patch, got {:?}",
            opened.effects
        );
    };
    assert!(
        open_frame.ops.iter().any(|op| matches!(
            op,
            PatchOp::RegionPatch { target, html }
                if target == "key:modal:edit" && html.contains("Modal Body")
        )),
        "modal open should patch only key:modal:edit, got {:?}",
        open_frame.ops
    );
}

#[tokio::test]
async fn without_region_patch_cap_server_emits_morph_never_region_patch() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/admin/demo", || CompositeAdminPage {
            field_val: "initial".into(),
            modal_open: false,
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/admin/demo", None, viewer.clone())
        .await
        .unwrap();

    // 1) 未声明 region-patch 能力时，结构变更（弹窗开关）不得下发 RegionPatch，必须回退 Effect::Morph。
    let opened_without_cap = runtime
        .handle(call_msg(&mounted, "toggle_modal", 0), &viewer)
        .await
        .unwrap();
    assert!(
        matches!(
            opened_without_cap.effects.first(),
            Some(Effect::Morph { .. })
        ),
        "without capability marker server must emit Effect::Morph, got {:?}",
        opened_without_cap.effects
    );
    assert!(
        !opened_without_cap.effects.iter().any(|e| matches!(
            e,
            Effect::Patch { frame, .. }
                if frame.ops.iter().any(|op| matches!(
                    op,
                    PatchOp::RegionPatch { .. }
                        | PatchOp::RegionInsert { .. }
                        | PatchOp::RegionRemove { .. }
                        | PatchOp::RegionMove { .. }
                ))
        )),
        "server must never emit RegionPatch without client capability"
    );

    // 2) 显式声明能力后，下一次结构变更正常下发 RegionPatch。
    let closed_with_cap = crate::with_region_patch_cap(
        true,
        runtime.handle(call_msg(&mounted, "toggle_modal", 1), &viewer),
    )
    .await
    .unwrap();
    assert!(
        matches!(
            closed_with_cap.effects.first(),
            Some(Effect::Patch { frame, .. })
                if frame.ops.iter().any(|op| matches!(op, PatchOp::RegionPatch { .. }))
        ),
        "with capability marker server should emit RegionPatch, got {:?}",
        closed_with_cap.effects
    );

    // 3) 换回无能力头请求（如旧脚本连到同一页），立即降级回 Effect::Morph，不沿用旧能力。
    let reopened_without_cap = crate::with_region_patch_cap(
        false,
        runtime.handle(call_msg(&mounted, "toggle_modal", 2), &viewer),
    )
    .await
    .unwrap();
    assert!(
        matches!(
            reopened_without_cap.effects.first(),
            Some(Effect::Morph { .. })
        ),
        "missing capability header must downgrade back to Effect::Morph, got {:?}",
        reopened_without_cap.effects
    );

    // 4) 跨版本滚动升级防退步：无能力头的动态响应必须过滤掉 BeforeAlpine 脚本，避免旧浏览器 Alpine 启动后重挂报错。
    let mixed_assets = crate::Assets::default()
        .scripts([crate::script!(file: "assets/kxed-sdui-components.js").before_alpine()]);
    let legacy_descriptors =
        crate::runtime::delivery::response_descriptors(&mixed_assets, &[], false);
    assert!(
        !legacy_descriptors.iter().any(|d| matches!(
            d,
            crate::AssetDescriptor::Script {
                order: crate::ScriptOrder::BeforeAlpine,
                ..
            }
        )),
        "legacy client response must omit BeforeAlpine scripts, got {legacy_descriptors:?}"
    );
    let modern_descriptors =
        crate::runtime::delivery::response_descriptors(&mixed_assets, &[], true);
    assert!(
        modern_descriptors.iter().any(|d| matches!(
            d,
            crate::AssetDescriptor::Script {
                order: crate::ScriptOrder::BeforeAlpine,
                ..
            }
        )),
        "capable client response should keep BeforeAlpine scripts"
    );
}
