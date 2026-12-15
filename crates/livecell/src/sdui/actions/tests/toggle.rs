use crate::sdui::actions::{modal_field, Action, ActionOutcome, ActionSet, Modal, ToggleAction};
use crate::sdui::i18n::Locale;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{Color, Size};
use crate::sdui::{
    ComponentEvent, ComponentFuture, Effect, EventCtx, List, ListState, LiveComponent, LiveError,
    LiveResult, LivecellRuntime, MemoryRecords, MountCtx, OverlayPlacement, PreEscaped,
    ProcedureInfo, ProcedureKind, ProcedureRunner, Record, RecordPage, RenderCtx, RenderOperation,
    Schema, SchemaComponentExt, SchemaRender, Table, TableState, TextColumn, TextInput, Viewer,
};
use serde_json::{json, Value};
use std::any::Any;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Runner {
    calls: Mutex<Vec<(String, Value)>>,
}

impl ProcedureRunner for Runner {
    fn call<'a>(
        &'a self,
        _viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push((name.to_owned(), input));
            Ok(Value::Null)
        })
    }

    fn admit_many<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _name: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async move {
            match keys.is_empty() {
                true => Ok(vec![true]),
                false => Ok(keys
                    .iter()
                    .map(|k| k.as_u64().is_some_and(|id| id <= 3))
                    .collect()),
            }
        })
    }

    fn validate<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _name: &'a str,
        _input: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Ok(()) })
    }

    fn describe(&self, _name: &str) -> Option<ProcedureInfo> {
        Some(ProcedureInfo::new(ProcedureKind::Mutation, false, false))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn toggle_presets_localize_and_confirm_directionally() {
    for (tag, enable_lbl, disable_lbl, heading, pub_lbl, unpub_lbl, pin_lbl, unpin_lbl) in [
        (
            "zh-CN",
            "启用",
            "停用",
            "停用这条记录？",
            "发布",
            "取消发布",
            "置顶",
            "取消置顶",
        ),
        (
            "en",
            "Enable",
            "Disable",
            "Disable this record?",
            "Publish",
            "Unpublish",
            "Pin",
            "Unpin",
        ),
        (
            "hi",
            "सक्षम करें",
            "अक्षम करें",
            "यह रिकॉर्ड अक्षम करें?",
            "प्रकाशित करें",
            "अप्रकाशित करें",
            "पिन करें",
            "अनपिन करें",
        ),
    ] {
        let locale = Locale::parse(tag).unwrap();
        let page = RenderCtx::new("p", 0).with_locale(&locale, None);
        let off = json!({"enabled": false, "published": false, "pinned": false});
        let on = json!({"enabled": true, "published": true, "pinned": true});
        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let base = ClosureCtx::for_render(&errors, &off, &viewer, RenderOperation::Direct, false)
            .with_page_language(page);

        let enable = ToggleAction::enable_disable("toggle", "enabled");
        let off_html = enable.render_schema_to_string(&base.for_record(&off));
        assert!(off_html.contains(enable_lbl), "{tag}: {off_html}");
        assert!(!off_html.contains("role=\"alertdialog\""), "{off_html}");
        assert!(off_html.contains("data-livecell-click=\"toggle\""));
        crate::sdui::csp_subset::assert_csp_subset(&off_html);

        let on_html = enable.render_schema_to_string(&base.for_record(&on));
        assert!(on_html.contains(disable_lbl), "{tag}: {on_html}");
        assert!(on_html.contains("kxed-color-warning"), "{on_html}");
        assert!(on_html.contains("role=\"alertdialog\""), "{on_html}");
        assert!(on_html.contains(heading), "{on_html}");
        crate::sdui::csp_subset::assert_csp_subset(&on_html);

        let publish = ToggleAction::publish_unpublish("pub", "published");
        assert!(publish
            .render_schema_to_string(&base.for_record(&off))
            .contains(pub_lbl));
        assert!(publish
            .render_schema_to_string(&base.for_record(&on))
            .contains(unpub_lbl));

        let pin = ToggleAction::pin_unpin("pin", "pinned");
        assert!(pin
            .render_schema_to_string(&base.for_record(&off))
            .contains(pin_lbl));
        assert!(pin
            .render_schema_to_string(&base.for_record(&on))
            .contains(unpin_lbl));
    }
}

#[test]
fn toggle_supports_scalar_matching_custom_values_record_fallback_and_modal() {
    let errors = BTreeMap::new();
    let empty_page = json!({});
    let viewer = Viewer::anonymous();
    let rec_on = json!({"status": "on_sale", "active": 1});
    let rec_off = json!({"status": "off_shelf", "active": 0});

    let toggle = ToggleAction::make("switchSale", "status")
        .when_value("on_sale")
        .values("on_sale", "off_shelf")
        .value_field("target_status")
        .turn_on_label("Put on sale")
        .turn_off_label("Take off shelf")
        .turn_on_color(Color::Success)
        .turn_off_color(Color::Danger)
        .turn_on_icon(PreEscaped("<svg data-on></svg>".to_string()))
        .turn_off_icon(PreEscaped("<svg data-off></svg>".to_string()))
        .turn_on_tooltip("Open sale")
        .turn_off_tooltip("Close sale")
        .confirm_both("Confirm open?", "Confirm close?")
        .confirm_turn_on_description("Customers can buy")
        .confirm_turn_off_description("Hidden from shop")
        .confirm_turn_on_color(Color::Primary)
        .confirm_turn_off_color(Color::Danger)
        .popconfirm_placement(OverlayPlacement::Start)
        .size(Size::Sm);

    let ctx_page = ClosureCtx::for_render(
        &errors,
        &empty_page,
        &viewer,
        RenderOperation::Direct,
        false,
    );
    let header_on = toggle.render_schema_to_string(&ctx_page.with_record(&rec_on));
    assert!(header_on.contains("Take off shelf"), "{header_on}");
    assert!(header_on.contains("kxed-color-danger"));
    assert!(header_on.contains("<svg data-off></svg>"));
    assert!(header_on.contains("Close sale"));
    assert!(header_on.contains("Confirm close?"));
    assert!(header_on.contains("Hidden from shop"));
    assert!(header_on.contains("data-placement=\"start\""));
    assert!(header_on.contains("data-kxed-size=\"sm\""));

    let header_off = toggle.render_schema_to_string(&ctx_page.with_record(&rec_off));
    assert!(header_off.contains("Put on sale"), "{header_off}");
    assert!(header_off.contains("kxed-color-success"));
    assert!(header_off.contains("<svg data-on></svg>"));
    assert!(header_off.contains("Open sale"));
    assert!(header_off.contains("Confirm open?"));
    assert!(header_off.contains("Customers can buy"));
    assert!(header_off.contains("kxed-color-primary"));

    let modal_html = toggle
        .requires_modal_confirmation()
        .render_schema_to_string(&ctx_page.with_record(&rec_on));
    assert!(modal_html.contains("role=\"dialog\""), "{modal_html}");
    assert!(!modal_html.contains("role=\"alertdialog\""));
    crate::sdui::csp_subset::assert_csp_subset(&modal_html);

    let using_html = ToggleAction::make("custom", "ignored")
        .state_using(|ctx| ctx.get("active").and_then(Value::as_i64) == Some(1))
        .turn_on_label("Turn On")
        .turn_off_label("Turn Off")
        .render_schema_to_string(&ctx_page.for_record(&rec_on));
    assert!(using_html.contains("Turn Off"));

    let checked_html = ToggleAction::make("chk", "ignored")
        .checked(false)
        .turn_on_label("Is Off")
        .turn_off_label("Is On")
        .render_schema_to_string(&ctx_page);
    assert!(checked_html.contains("Is Off"));
}

#[test]
#[should_panic(expected = "mixes .run with .arguments or .metadata")]
fn toggle_run_then_arguments_panics() {
    let _ = ToggleAction::make("t", "active")
        .run("items.toggle")
        .arguments([json!(1)]);
}

#[test]
#[should_panic(expected = "mixes .run with .arguments or .metadata")]
fn toggle_metadata_then_run_panics() {
    let _ = ToggleAction::make("t", "active")
        .metadata(json!({"a": 1}))
        .run("items.toggle");
}

struct TableBoard {
    table: TableState,
    actions: ActionSet,
}

impl TableBoard {
    fn new() -> Self {
        let records = [
            Record::keyed(
                json!({"id": 1, "title": "Alpha", "status": "on_sale", "secret": "s1"}),
                "id",
                1,
            ),
            Record::keyed(
                json!({"id": 2, "title": "Beta", "status": "off_shelf", "secret": "s2"}),
                "id",
                2,
            ),
            Record::keyed(
                json!({"id": 4, "title": "Blocked", "status": "on_sale", "secret": "s4"}),
                "id",
                4,
            ),
        ];
        let toggle = ToggleAction::make("toggleSale", "status")
            .when_value("on_sale")
            .values("on_sale", "off_shelf")
            .value_field("next_status")
            .turn_on_label("上架")
            .turn_off_label("下架")
            .turn_on_success("已上架")
            .turn_off_success("已下架")
            .confirm_turn_off("确认下架？")
            .run("items.setStatus");
        let edit = Action::make("edit")
            .label("Edit")
            .modal(
                Modal::make("Edit item")
                    .fill_from_record()
                    .schema(Schema::new().component(TextInput::make("title"))),
            )
            .run("items.rename");
        Self {
            table: TableState::preloaded("items", RecordPage::new(records)),
            actions: ActionSet::new().row(toggle).row(edit),
        }
    }
}

impl LiveComponent for TableBoard {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.actions.collect(&self.table, ctx.procedures()?).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.actions.handle(&event, ctx, &self.table).await? {
            ActionOutcome::Ignored => Err(LiveError::not_found("unknown")),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        ctx.render(
            Table::make(&self.table)
                .column(TextColumn::make("title"))
                .row_actions(self.actions.row_actions()),
        )
    }
}

#[tokio::test]
async fn action_set_recomputes_toggle_from_snapshot_and_prefills_edit_modal() {
    let runtime = LivecellRuntime::default();
    let runner = Arc::new(Runner::default());
    assert!(runtime.set_procedure_runner(runner.clone()));
    runtime.page("/items", TableBoard::new).unwrap();

    let mut page = runtime
        .test("/items", Viewer::authenticated("ann"))
        .await
        .unwrap();
    let html = page.html();
    assert!(html.contains("value=\"Alpha\""), "{html}");
    assert!(html.contains("value=\"Beta\""), "{html}");
    assert!(!html.contains("s1"));

    // 伪造额外目标值参数必须被拒绝，不允许客户端篡改切换目标。
    let forged = page
        .call("toggleSale", [json!("1"), json!("on_sale")])
        .await
        .unwrap();
    assert_eq!(forged.error.as_ref().unwrap().code, "component_forbidden");

    let refused = page.call("toggleSale", [json!("4")]).await.unwrap();
    assert_eq!(refused.error.as_ref().unwrap().code, "component_forbidden");

    page.call("toggleSale", [json!("1")]).await.unwrap();
    page.call("toggleSale", [json!("2")]).await.unwrap();
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [
            (
                "items.setStatus".to_owned(),
                json!({"id": 1, "next_status": "off_shelf"})
            ),
            (
                "items.setStatus".to_owned(),
                json!({"id": 2, "next_status": "on_sale"})
            ),
        ]
    );
    assert!(page.effects().iter().any(
        |e| matches!(e, Effect::Morph { target, html } if target == "livecell-notifications" && html.contains("已上架"))
    ));

    // fill_from_record 提交：未修改字段用服务端快照垫底，不泄漏非 schema 字段；用户修改优先。
    runner.calls.lock().unwrap().clear();
    page.call("edit", [json!("1")]).await.unwrap();
    let field_path = format!("field:{}", modal_field("edit:2", "title"));
    page.set(field_path, "Beta Updated");
    page.call("edit", [json!("2")]).await.unwrap();
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [
            (
                "items.rename".to_owned(),
                json!({"id": 1, "title": "Alpha"})
            ),
            (
                "items.rename".to_owned(),
                json!({"id": 2, "title": "Beta Updated"})
            ),
        ]
    );
}

#[test]
fn modal_fill_from_record_falls_back_until_store_overrides() {
    let errors = BTreeMap::new();
    let record = json!({"id": 1, "reason": "from record"});
    let empty_store = json!({});
    let viewer = Viewer::anonymous();
    let modal = Modal::make("Edit")
        .fill_from_record()
        .schema(Schema::new().component(TextInput::make("reason").live()));
    let action = Action::make("edit").key("edit-1").modal(modal.clone());

    let base_empty = ClosureCtx::for_render(
        &errors,
        &empty_store,
        &viewer,
        RenderOperation::Direct,
        false,
    );
    let ctx_empty = base_empty.for_record(&record);
    let html_prefilled = action.render_schema_to_string(&ctx_empty);
    assert!(
        html_prefilled.contains("value=\"from record\""),
        "{html_prefilled}"
    );

    let slide_html = Action::make("edit")
        .key("edit-1")
        .modal(modal.slide_over())
        .render_schema_to_string(&ctx_empty);
    assert!(slide_html.contains("value=\"from record\""), "{slide_html}");

    let edited_store = json!({"$modal:edit-1": {"reason": "from store"}});
    let base_edited = ClosureCtx::for_render(
        &errors,
        &edited_store,
        &viewer,
        RenderOperation::Event,
        false,
    );
    let ctx_edited = base_edited.for_record(&record);
    let html_edited = action.render_schema_to_string(&ctx_edited);
    assert!(
        html_edited.contains("value=\"from store\""),
        "{html_edited}"
    );
    assert!(!html_edited.contains("from record"), "{html_edited}");
}

struct FeedBoard {
    list: ListState,
    actions: ActionSet,
}

impl FeedBoard {
    fn new() -> Self {
        let records = [
            json!({"id": 1, "name": "Post A", "pinned": false}),
            json!({"id": 2, "name": "Post B", "pinned": true}),
        ];
        let mut list = ListState::new("feed", Arc::new(MemoryRecords::new(records)));
        list.read_location("/feed", None);
        Self {
            list,
            actions: ActionSet::new()
                .row(
                    ToggleAction::pin_unpin("pin", "pinned")
                        .turn_on_success("Pinned!")
                        .turn_off_success("Unpinned!")
                        .run("posts.pin"),
                )
                .bulk(
                    Action::make("archive")
                        .label("Archive")
                        .run("posts.archive"),
                ),
        }
    }
}

impl LiveComponent for FeedBoard {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.list.load().await;
        self.actions.collect(&self.list, ctx.procedures()?).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.actions.handle(&event, ctx, &self.list).await? {
            ActionOutcome::Ignored => Err(LiveError::not_found("unknown")),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        ctx.render(
            List::make(&self.list)
                .title(|ctx: &ClosureCtx<'_>| crate::sdui::cell_text(ctx.get("name")))
                .selectable()
                .actions(self.actions.row_actions())
                .bulk_actions(self.actions.bulk_actions()),
        )
    }
}

#[tokio::test]
async fn action_set_collects_and_handles_list_state_via_action_records() {
    let runtime = LivecellRuntime::default();
    let runner = Arc::new(Runner::default());
    assert!(runtime.set_procedure_runner(runner.clone()));
    runtime.page("/feed", FeedBoard::new).unwrap();

    let mut page = runtime
        .test("/feed", Viewer::authenticated("ann"))
        .await
        .unwrap();
    let html = page.html();
    assert!(html.contains(">Pin<"), "{html}");
    assert!(html.contains(">Unpin<"), "{html}");

    page.call("pin", [json!("1")]).await.unwrap();
    page.set("field:$list.feed.selected", json!(["1", "2"]));
    page.call("archive", []).await.unwrap();
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [
            ("posts.pin".to_owned(), json!({"id": 1, "pinned": true})),
            ("posts.archive".to_owned(), json!({"ids": [1, 2]})),
        ]
    );
}
