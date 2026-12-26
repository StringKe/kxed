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

    let opened = runtime
        .handle(call_msg(&mounted, "toggle_modal", 2), &viewer)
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
