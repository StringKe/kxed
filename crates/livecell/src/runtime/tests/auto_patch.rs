use super::*;
use crate::{BlockSnapshot, ComponentCall, Lazy, PatchOp, PreEscaped};
use kxed_view::prelude::*;
use serde_json::json;

struct NotesFormPage {
    title: String,
    error: Option<String>,
    unsaved: bool,
    saving: bool,
    status: String,
}

impl NotesFormPage {
    fn new() -> Self {
        Self {
            title: "First note".to_owned(),
            error: None,
            unsaved: false,
            saving: false,
            status: "Ready".to_owned(),
        }
    }

    fn render_shell_sidebar(sink: &mut RenderSink<'_>) {
        let items: Vec<(usize, String)> = (0..24)
            .map(|i| (i, format!("Navigation item {i} — workspace section")))
            .collect();
        view! {
            <aside class="kxed-sidebar" aria-label="Sidebar navigation">
                <div class="kxed-brand">
                    <img src="/assets/logo.svg" alt="" aria-hidden="true">
                    <span>"Foundation Workspace"</span>
                </div>
                <nav class="kxed-nav-list">
                    @for (id, label) in &items key=*id {
                        <a href={format!("/section/{id}")} class="kxed-nav-item">{label}</a>
                    }
                </nav>
            </aside>
        }
        .render_to(sink);
    }

    fn render_help_footer(sink: &mut RenderSink<'_>) {
        let tips = [
            "Titles must be between 3 and 120 characters.",
            "Changes stay in draft until you click Save.",
            "Keyboard shortcuts: Cmd+S saves the current note.",
        ];
        view! {
            <footer class="kxed-form-help">
                <ul>
                    @for (idx, tip) in tips.iter().enumerate() key=idx {
                        <li>{*tip}</li>
                    }
                </ul>
            </footer>
        }
        .render_to(sink);
    }
}

impl LiveComponent for NotesFormPage {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        match event.target.as_str() {
            "submit_empty" => {
                self.title.clear();
                self.unsaved = true;
                self.error = Some("Title is required".to_owned());
                self.status = "Validation failed".to_owned();
            }
            "edit_title" => {
                self.title = event.payload["value"]
                    .as_str()
                    .unwrap_or("Updated title 99")
                    .to_owned();
                self.unsaved = true;
                self.error = None;
                self.status = "Draft".to_owned();
            }
            "save" => {
                self.unsaved = false;
                self.saving = false;
                self.error = None;
                self.status = format!("Saved: {}", self.title);
            }
            _ => {}
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let form_class = if self.unsaved {
            "kxed-resource-form is-dirty"
        } else {
            "kxed-resource-form"
        };
        let unsaved_attr = self.unsaved.then_some("");
        let invalid_attr = self.error.as_ref().map(|_| "true");
        let title = self.title.as_str();
        let error = self.error.as_deref();
        let saving = self.saving;
        let status = self.status.as_str();

        view! {
            <div class="kxed-panel-shell">
                {Lazy::new(Self::render_shell_sidebar)}
                <main class="kxed-main">
                    <form class={form_class} data-kxed-unsaved={unsaved_attr}>
                        <div class="kxed-field">
                            <label for="title">"Title"</label>
                            <input
                                id="title"
                                name="title"
                                type="text"
                                value={title}
                                aria-invalid={invalid_attr}
                                disabled={saving}
                            />
                            @if let Some(msg) = error {
                                <p class="kxed-field-error" role="alert">{msg}</p>
                            }
                        </div>
                        <div class="kxed-actions">
                            <button type="submit" disabled={saving}>"Save"</button>
                            <span class="kxed-status">{status}</span>
                        </div>
                    </form>
                    {Lazy::new(Self::render_help_footer)}
                </main>
            </div>
        }
        .render_to(sink);
    }
}

fn call_msg(
    mounted: &MountedPage,
    method: &str,
    rev: u64,
    payload: serde_json::Value,
) -> ClientMessage {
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
            params: vec![payload],
            metadata: json!({}),
        }],
        last_applied_seq: None,
    }
}

#[tokio::test]
async fn notes_form_sequence_emits_incremental_patches_with_tiny_payloads() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notes/3/edit", NotesFormPage::new).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/3/edit", None, viewer.clone())
        .await
        .unwrap();
    assert!(
        mounted.hydrate.is_some(),
        "initial SSR mount must emit HydrateManifest"
    );
    let full_html_bytes = mounted.html.len();
    assert!(
        full_html_bytes > 2000,
        "full page HTML should be realistic size"
    );

    // Step 1: empty submit -> aria-invalid + data-kxed-unsaved + validation error block + status text
    let step1 = runtime
        .handle(call_msg(&mounted, "submit_empty", 0, json!({})), &viewer)
        .await
        .unwrap();
    let Effect::Patch { frame: f1, .. } = &step1.effects[0] else {
        panic!(
            "step 1 should emit Effect::Patch, got {:?}",
            step1.effects[0]
        );
    };
    assert_eq!((f1.base_seq, f1.next_seq), (0, 1));
    assert!(f1.ops.iter().any(|op| matches!(
        op,
        PatchOp::SetAttr { name, value, .. } if name == "aria-invalid" && value == "true"
    )));
    assert!(f1.ops.iter().any(|op| matches!(
        op,
        PatchOp::ReplaceBlock { html, .. } if html.contains("Title is required")
    )));
    let f1_bytes = f1.to_json_bytes().unwrap().len();
    assert!(
        f1_bytes * 4 < full_html_bytes,
        "step 1 patch ({f1_bytes} B) must be much smaller than full HTML ({full_html_bytes} B)"
    );

    // Step 2: edit title -> updates value, removes aria-invalid, clears error block, updates status
    let step2 = runtime
        .handle(
            call_msg(
                &mounted,
                "edit_title",
                1,
                json!({"value": "Updated title 99"}),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let Effect::Patch { frame: f2, .. } = &step2.effects[0] else {
        panic!(
            "step 2 should emit Effect::Patch, got {:?}",
            step2.effects[0]
        );
    };
    assert_eq!((f2.base_seq, f2.next_seq), (1, 2));
    assert!(f2.ops.iter().any(|op| matches!(
        op,
        PatchOp::SetAttr { name, value, .. } if name == "value" && value == "Updated title 99"
    )));
    assert!(f2.ops.iter().any(|op| matches!(
        op,
        PatchOp::RemoveAttr { name, .. } if name == "aria-invalid"
    )));
    assert!(f2.ops.iter().any(|op| matches!(
        op,
        PatchOp::ReplaceBlock { html, .. } if html.is_empty()
    )));
    let f2_bytes = f2.to_json_bytes().unwrap().len();
    assert!(
        f2_bytes * 5 < full_html_bytes,
        "step 2 patch ({f2_bytes} B) must be much smaller than full HTML ({full_html_bytes} B)"
    );

    // Step 3: save -> removes data-kxed-unsaved, updates form class & status text
    let step3 = runtime
        .handle(call_msg(&mounted, "save", 2, json!({})), &viewer)
        .await
        .unwrap();
    let Effect::Patch { frame: f3, .. } = &step3.effects[0] else {
        panic!(
            "step 3 should emit Effect::Patch, got {:?}",
            step3.effects[0]
        );
    };
    assert_eq!((f3.base_seq, f3.next_seq), (2, 3));
    assert!(f3.ops.iter().any(|op| matches!(
        op,
        PatchOp::RemoveAttr { name, .. } if name == "data-kxed-unsaved"
    )));
    assert!(f3.ops.iter().any(|op| matches!(
        op,
        PatchOp::SetText { text, .. } if text == "Saved: Updated title 99"
    )));
    let f3_bytes = f3.to_json_bytes().unwrap().len();
    assert!(
        f3_bytes * 8 < full_html_bytes,
        "step 3 patch ({f3_bytes} B) must be much smaller than full HTML ({full_html_bytes} B)"
    );
}

struct FoundationCounterPage {
    count: u64,
}

impl LiveComponent for FoundationCounterPage {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        if event.target == "increment" {
            self.count += 1;
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let count = self.count;
        view! {
            <section x-data="{open:true}">
                {Lazy::new(NotesFormPage::render_shell_sidebar)}
                <h1>"Page A"</h1>
                <button type="button" data-livecell-click="increment">{format!("Count {count}")}</button>
                {Lazy::new(NotesFormPage::render_help_footer)}
            </section>
        }
        .render_to(sink);
    }
}

#[tokio::test]
async fn counter_with_lazy_nav_and_footer_emits_single_set_text_patch() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/counter-lazy", || FoundationCounterPage { count: 0 })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/counter-lazy", None, viewer.clone())
        .await
        .unwrap();
    assert!(mounted.hydrate.is_some());
    let full_html_bytes = mounted.html.len();

    for step in 1..=2u64 {
        let out = runtime
            .handle(
                call_msg(&mounted, "increment", step - 1, json!({})),
                &viewer,
            )
            .await
            .unwrap();
        let Effect::Patch { frame, .. } = &out.effects[0] else {
            panic!(
                "click {step} should emit Effect::Patch, got {:?}",
                out.effects[0]
            );
        };
        assert_eq!(
            frame.ops,
            vec![PatchOp::SetText {
                slot: 1,
                text: format!("Count {step}"),
            }]
        );
        let patch_bytes = frame.to_json_bytes().unwrap().len();
        assert!(
            patch_bytes < 120 && patch_bytes * 20 < full_html_bytes,
            "counter patch ({patch_bytes} B) vs full HTML ({full_html_bytes} B)"
        );
    }
}

struct SnapshotRawPage {
    changed: bool,
}

impl SnapshotRawPage {
    fn view(&self) -> impl View {
        let value = if self.changed {
            "<b>new</b>"
        } else {
            "<b>old</b>"
        };
        view! { <section><h1>"Keep"</h1><article>{PreEscaped(value)}</article></section> }
    }
}

impl LiveComponent for SnapshotRawPage {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> crate::LiveResult {
        self.changed = true;
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        self.view().render_to(sink);
    }

    fn snapshot(&self, _: RenderCtx<'_>) -> Option<BlockSnapshot> {
        Some(self.view().snapshot())
    }
}

#[tokio::test]
async fn snapshot_raw_html_change_never_sends_empty_full_sync() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/raw", || SnapshotRawPage { changed: false })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/raw", None, viewer.clone()).await.unwrap();
    let out = runtime
        .handle(call_msg(&mounted, "edit", 0, json!({})), &viewer)
        .await
        .unwrap();
    let Effect::Patch { frame, .. } = &out.effects[0] else {
        panic!(
            "expected Effect::Patch with populated FullSync, got {:?}",
            out.effects[0]
        );
    };
    assert_eq!(frame.ops.len(), 1);
    let PatchOp::FullSync { html } = &frame.ops[0] else {
        panic!("expected FullSync, got {:?}", frame.ops[0]);
    };
    assert!(!html.is_empty(), "FullSync html must never be empty");
    assert!(
        html.contains("Keep") && html.contains("<b>new</b>"),
        "{html}"
    );
}

struct AutoTemplatePage {
    tpl_title: &'static str,
    body: &'static str,
}

impl LiveComponent for AutoTemplatePage {
    async fn event(&mut self, event: ComponentEvent, _: &mut EventCtx<'_>) -> crate::LiveResult {
        match event.target.as_str() {
            "edit_body" => self.body = "A2",
            "edit_tpl" => self.tpl_title = "shown",
            _ => {}
        }
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let title = self.tpl_title;
        let body = self.body;
        view! {
            <div>
                <template><i title={title}></i></template>
                <p>{body}</p>
                <p>{"B"}</p>
            </div>
        }
        .render_to(sink);
    }
}

#[tokio::test]
async fn auto_template_shifts_slots_and_falls_back_when_template_mutates() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/tpl", || AutoTemplatePage {
            tpl_title: "hidden",
            body: "A",
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/tpl", None, viewer.clone()).await.unwrap();

    let out1 = runtime
        .handle(call_msg(&mounted, "edit_body", 0, json!({})), &viewer)
        .await
        .unwrap();
    let Effect::Patch { frame, .. } = &out1.effects[0] else {
        panic!(
            "body edit after unchanged template should patch, got {:?}",
            out1.effects[0]
        );
    };
    assert_eq!(
        frame.ops,
        vec![PatchOp::SetText {
            slot: 1,
            text: "A2".to_owned(),
        }]
    );

    let out2 = runtime
        .handle(call_msg(&mounted, "edit_tpl", 1, json!({})), &viewer)
        .await
        .unwrap();
    assert!(
        matches!(&out2.effects[0], Effect::Morph { html, .. } if html.contains("title=\"shown\"")),
        "mutation inside <template> must fall back to Effect::Morph, got {:?}",
        out2.effects[0]
    );
}
