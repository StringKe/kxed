use super::support::{Drafts, Notes};
use crate::{
    CreatePage, EditPage, ListPage, ResourceContract, ResourceError, ResourceErrorKind,
    ResourceRoutes, ViewPage,
};
use kxed_livecell_sdui::table::RecordError;
use kxed_livecell_sdui::{
    ComponentEvent, Dashboard, EventCtx, Html, LiveComponent, LiveError, LiveErrorKind, LiveResult,
    LivecellRuntime, MountCtx, RenderCtx, Text, Viewer,
};

#[test]
fn record_errors_map_to_the_resource_kind_of_each_failure() {
    let cases = [
        (RecordError::new("offline"), ResourceErrorKind::Failed),
        (
            RecordError::forbidden("no access"),
            ResourceErrorKind::Denied,
        ),
        (
            RecordError::permanent("bad cursor"),
            ResourceErrorKind::Invalid,
        ),
    ];
    for (record, kind) in cases {
        let message = record.message().to_string();
        let error = ResourceError::from(record);
        assert_eq!(error.kind(), kind, "{message}");
        assert_eq!(error.message(), message);
    }
}

/// Conflict 与 Invalid 都转成 permanent，回到 Resource 时统一读作输入非法。
#[test]
fn kinds_survive_a_round_trip_through_record_error() {
    for (kind, back) in [
        (ResourceErrorKind::Denied, ResourceErrorKind::Denied),
        (ResourceErrorKind::Failed, ResourceErrorKind::Failed),
        (ResourceErrorKind::Invalid, ResourceErrorKind::Invalid),
        (ResourceErrorKind::Conflict, ResourceErrorKind::Invalid),
    ] {
        let error = ResourceError::from(RecordError::from(ResourceError::new(kind, "x")));
        assert_eq!(error.kind(), back);
    }
}

/// 公开类别带原文与字段上 wire；`Failed` 只剩固定文案，原文留在日志 detail 里。
#[test]
fn resource_errors_map_to_live_error_kinds() {
    for (error, kind) in [
        (ResourceError::not_found("gone"), LiveErrorKind::NotFound),
        (ResourceError::denied("no"), LiveErrorKind::Forbidden),
        (ResourceError::conflict("taken"), LiveErrorKind::Conflict),
        (
            ResourceError::unconfirmed("check"),
            LiveErrorKind::Unconfirmed,
        ),
    ] {
        let message = error.message().to_string();
        let live = LiveError::from(error);
        assert_eq!((live.kind(), live.message()), (kind, message.as_str()));
    }
    let invalid = LiveError::from(ResourceError::invalid("too big").on_field("amount"));
    assert_eq!(invalid.kind(), LiveErrorKind::Invalid);
    assert_eq!(invalid.fields()["amount"], ["too big"]);
    let failed = LiveError::from(ResourceError::failed("db at 10.0.0.1 down"));
    assert_eq!(failed.kind(), LiveErrorKind::Unavailable);
    assert!(!failed.message().contains("10.0.0.1"));
    assert!(failed.detail().contains("10.0.0.1"));
}

#[test]
fn invalid_input_is_a_warning_that_can_name_its_field() {
    let error = ResourceError::invalid("Amount is over the limit").on_field("amount");
    assert_eq!(error.kind(), ResourceErrorKind::Invalid);
    assert_eq!(error.level(), "warning");
    assert_eq!(error.field(), Some("amount"));
    assert_eq!(ResourceError::conflict("taken").field(), None);
    assert!(!RecordError::from(error).is_retryable());
}

#[test]
fn a_validation_result_returns_every_failing_field_in_one_error() {
    let errors = std::collections::BTreeMap::from([
        ("title".to_string(), vec!["Title is required".to_string()]),
        (
            "amount".to_string(),
            vec!["Amount must be an integer".to_string()],
        ),
    ]);
    let error = ResourceError::from_validation(errors.clone()).expect("two fields failed");
    assert_eq!(error.kind(), ResourceErrorKind::Invalid);
    assert_eq!(error.field(), Some("amount"));
    assert_eq!(error.field_errors(), &errors);
    assert!(error.builtin_message().is_some());
    let live = LiveError::from(error.clone());
    assert_eq!(live.fields(), &errors);
    assert_eq!(ResourceError::from(live).field_errors(), &errors);
    assert!(ResourceError::from_validation(Default::default()).is_none());
}

/// 一步校验：合格时放行，不合格时是带字段错误的 `Invalid`；知道语言时文案按 locale 取目录。
#[test]
fn validate_rejects_in_one_call_and_localizes_when_the_locale_is_known() {
    use kxed_livecell_sdui::{Language, Rule, Schema, TextInput, Validator};
    let validator = Validator::from_schema(
        Schema::new().component(
            TextInput::make("title")
                .label("Title")
                .rule(Rule::required()),
        ),
    );
    let viewer = Viewer::authenticated("ada");
    let filled = serde_json::json!({"title": "Quarterly report"});
    assert!(ResourceError::validate(&validator, &filled, &viewer).is_ok());
    let empty = serde_json::json!({"title": ""});
    let english = ResourceError::validate(&validator, &empty, &viewer).unwrap_err();
    assert_eq!(english.kind(), ResourceErrorKind::Invalid);
    assert_eq!(english.field(), Some("title"));
    let zh = Language::parse("zh-CN").unwrap();
    let chinese = ResourceError::validate_localized(&validator, &empty, &viewer, &zh).unwrap_err();
    assert_eq!(chinese.field(), Some("title"));
    assert_ne!(chinese.field_errors(), english.field_errors());
}

#[test]
fn default_routes_follow_the_plural_label() {
    assert_eq!(
        <Drafts as ResourceContract>::routes().index(),
        "/draft-notes"
    );
    assert_eq!(<Notes as ResourceContract>::routes().index(), "/notes");
}

#[test]
fn routes_derive_the_four_addresses() {
    let routes = ResourceRoutes::new("admin/notes/");
    assert_eq!(routes.index(), "/admin/notes");
    assert_eq!(routes.create(), "/admin/notes/create");
    assert_eq!(routes.view("7"), "/admin/notes/7");
    assert_eq!(routes.edit("7"), "/admin/notes/7/edit");
    assert_eq!(routes.view_pattern(), "/admin/notes/{id}");
    assert_eq!(routes.edit_pattern(), "/admin/notes/{id}/edit");
    assert_eq!(routes.key(), "admin-notes");
    assert_eq!(routes.patterns().len(), 4);
}

#[test]
fn record_ids_are_escaped_into_one_path_segment() {
    let routes = ResourceRoutes::new("/notes");
    assert_eq!(routes.view("a/b"), "/notes/a%2Fb");
    assert_eq!(routes.edit("a b"), "/notes/a%20b/edit");
}

struct RouteProbe {
    page: &'static str,
    id: Option<String>,
}

impl LiveComponent for RouteProbe {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.id = ResourceRoutes::new("/users").id_of(ctx).map(str::to_string);
        Ok(())
    }

    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text(&format!(
            "{}:{}",
            self.page,
            self.id.as_deref().unwrap_or("-")
        ))
    }
}

#[tokio::test]
async fn a_record_named_like_the_create_segment_opens_its_view_page() {
    let routes = ResourceRoutes::new("/users");
    let runtime = LivecellRuntime::default();
    for (pattern, page) in [
        (routes.create_pattern(), "create"),
        (routes.view_pattern(), "view"),
    ] {
        runtime
            .page(pattern, move || RouteProbe { page, id: None })
            .unwrap();
    }
    let view = routes.view("create");
    assert_ne!(view, routes.create());
    let mounted = runtime
        .mount(&view, None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(
        mounted.html.__rendered().contains("view:create"),
        "{}",
        mounted.html.__rendered()
    );
}

#[test]
fn custom_id_parameter_shows_up_in_the_patterns() {
    let routes = ResourceRoutes::new("/notes").with_id_param("note");
    assert_eq!(routes.id_param(), "note");
    assert_eq!(routes.view_pattern(), "/notes/{note}");
    assert_eq!(routes.edit_pattern(), "/notes/{note}/edit");
}

/// 宿主把 `document_title()` 交给 `Layout::document` 写 `<title>`，因此四页与仪表盘都必须在没有 mount 的情况下就答得出自己的标题。
#[test]
fn every_page_answers_its_document_title_before_mounting() {
    let notes = Notes::seed();
    assert_eq!(
        ListPage::make(notes.clone()).document_title(),
        Some("Notes")
    );
    assert_eq!(
        CreatePage::make(notes.clone()).document_title(),
        Some("New Note")
    );
    assert_eq!(
        EditPage::make(notes.clone()).document_title(),
        Some("Edit Note")
    );
    assert_eq!(ViewPage::make(notes).document_title(), Some("Note"));
    assert_eq!(
        Dashboard::make("Overview").document_title(),
        Some("Overview")
    );
}

/// 页头标题可以被覆盖，文档标题不跟着变：`<title>` 与 `<h1>` 是两件事。
#[test]
fn overriding_the_heading_leaves_the_document_title_alone() {
    let page = ListPage::make(Notes::seed()).heading("All notes");
    assert_eq!(page.document_title(), Some("Notes"));
}

/// 页头标题与副标题与 `submit_label` 同一种值：目录 key 在 mount 时按页面语言解析，字面文案原样显示。
#[tokio::test]
async fn page_headings_take_catalog_keys() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/notes", || {
            ListPage::make(Notes::seed())
                .heading(Text::msg("fly-list-no-match"))
                .subheading("Pinned first")
        })
        .expect("list route");
    let mounted = runtime.mount("/notes", None, Viewer::anonymous()).await;
    let html = mounted.expect("mount list").html.__rendered().to_string();
    assert!(html.contains("No matching records"), "{html}");
    assert!(html.contains("Pinned first"), "{html}");
    assert!(!html.contains("fly-list-no-match"), "{html}");
}

#[test]
fn inline_names_lowercase_plain_words_and_keep_acronyms() {
    use crate::resource::feedback::inline_name;
    assert_eq!(inline_name("Order"), "order");
    assert_eq!(inline_name("Sales Order"), "sales order");
    assert_eq!(inline_name("API Key"), "API key");
    assert_eq!(inline_name("iPhone"), "iPhone");
    assert_eq!(inline_name("订单"), "订单");
}
