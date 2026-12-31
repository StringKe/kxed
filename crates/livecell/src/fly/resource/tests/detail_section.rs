//! `in_detail_section`：记录动作排在详情页指定分节的标题右侧，不进页头；放行、可见、弹窗与执行仍走页头动作那一套。

use super::modals::open_all;
use crate::fly::resource::{
    ActionScope, ActionTarget, EditPage, PageSlotCtx, PageSlots, ResourceAccess, ResourceAction,
    ResourceContract, ResourceError, ResourceRoutes, ViewContent, ViewPage, ViewTab,
};
use crate::sdui::{
    ClosureCtx, LivecellRuntime, Modal, Schema, Section, TextBlock, TextInput, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const UNPLACED: &str = "in_detail_section() names a Section key";

/// 分节放在哪里由记录的 `place` 决定：`detail`、`slots`（正文槽位）、`tabs`（没打开的页签）、`hidden`（分节随记录隐藏）。
#[derive(Clone)]
struct Channels {
    place: &'static str,
    calls: Arc<Mutex<Vec<(String, u64, Value)>>>,
}

fn link_card(shown: bool) -> Section {
    let settings = Section::make("Settings")
        .key("settings")
        .schema(Schema::new().component(TextBlock::make("pixel 100")));
    Section::make("Links")
        .key("links")
        .visible(shown)
        .schema(Schema::new().component(settings))
}

fn action(name: &str, section: &str) -> ResourceAction {
    ResourceAction::new(name, ActionScope::Record)
        .in_detail_section(section)
        .configure(|action| action.label(name))
}

impl ResourceContract for Channels {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/channels")
    }

    fn label() -> String {
        "Channel".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn detail(record: &Value) -> Schema {
        match record["place"].as_str() {
            Some("detail") => Schema::new().component(link_card(true)),
            Some("hidden") => Schema::new().component(link_card(false)),
            _ => Schema::new().component(TextBlock::make("plain")),
        }
    }

    fn view_slots(&self, _: &PageSlotCtx<'_>) -> PageSlots {
        match self.place {
            "slots" => PageSlots::new().before_content(link_card(true)),
            _ => PageSlots::new(),
        }
    }

    fn view_content(&self, _: &Value) -> Option<ViewContent> {
        let links = Schema::new().component(link_card(true));
        (self.place == "tabs").then(|| {
            ViewContent::new()
                .tab(ViewTab::new("overview", "Overview").detail())
                .tab(ViewTab::new("links", "Links").schema(links))
        })
    }

    fn actions(&self) -> Vec<ResourceAction> {
        let switch = action("switch_pixel", "settings").configure(|action| {
            action.modal(Modal::make("Switch pixel").schema([TextInput::make("pixel")]))
        });
        vec![
            action("probe", "links"),
            switch,
            action("forbidden", "links"),
            action("archived_only", "links").visible_if(|ctx: &ClosureCtx<'_>| {
                ctx.get("archived").and_then(Value::as_bool) == Some(true)
            }),
            ResourceAction::new("disable", ActionScope::Record)
                .configure(|action| action.label("disable")),
        ]
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "name": "Main", "place": self.place, "archived": false}))
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        action: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(action != "forbidden")
    }

    async fn run_action(
        &self,
        _: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let ActionTarget::Record(id) = target else {
            return Err(ResourceError::denied("record only"));
        };
        let call = (action.to_owned(), *id, data.clone());
        self.calls.lock().unwrap().push(call);
        Ok(())
    }
}

fn runtime(place: &'static str) -> (LivecellRuntime, Channels) {
    let channels = Channels {
        place,
        calls: Arc::default(),
    };
    let runtime = LivecellRuntime::default();
    let (view, edit) = (channels.clone(), channels.clone());
    runtime
        .page("/channels/{id}", move || ViewPage::make(view.clone()))
        .unwrap();
    runtime
        .page("/channels/{id}/edit", move || EditPage::make(edit.clone()))
        .unwrap();
    (runtime, channels)
}

/// 页头与正文各自的 HTML。
fn split(html: &str) -> (&str, &str) {
    let header = html.find("<header").expect("page header");
    let end = header + html[header..].find("</header>").expect("header end");
    (&html[header..end], &html[end..])
}

fn method(name: &str) -> String {
    format!("$resource.action.{name}")
}

#[tokio::test]
async fn record_actions_sit_in_their_sections_and_run_like_header_actions() {
    let (logs, _subscriber) = kxed_core::testing::CapturedLogs::install();
    for place in ["detail", "slots"] {
        let (runtime, channels) = runtime(place);
        let mut page = runtime
            .test("/channels/7", Viewer::anonymous())
            .await
            .unwrap();
        let html = crate::fly::strip_kx_anchors(page.html());
        let (header, body) = split(&html);
        for name in ["probe", "switch_pixel"] {
            assert!(!header.contains(&method(name)), "{name}: {header}");
            assert!(body.contains(&method(name)), "{name}: {body}");
        }
        assert!(header.contains(&method("disable")), "{header}");
        assert!(!body.contains(&method("disable")), "{body}");
        assert!(!html.contains(&method("forbidden")), "{html}");
        assert!(!html.contains(&method("archived_only")), "{html}");
        // 外层分节的动作在内层分节之前，内层小面板的动作在内层标题之后。
        let at = |text: &str| body.find(text).unwrap_or_else(|| panic!("{text}: {body}"));
        assert!(at("Links</h2>") < at(&method("probe")));
        assert!(at(&method("probe")) < at("Settings</h2>"));
        assert!(at("Settings</h2>") < at(&method("switch_pixel")));
        assert!(at(&method("switch_pixel")) < at("pixel 100"));

        page.call(&method("probe"), [json!("7")]).await.unwrap();
        let opened = open_all(&mut page, "switch_pixel").await;
        assert!(opened.contains("Switch pixel"), "{opened}");
        let calls = channels.calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!((calls[0].0.as_str(), calls[0].1), ("probe", 7));
    }
    assert!(logs.containing(UNPLACED).is_empty());
}

#[tokio::test]
async fn an_unknown_section_is_reported_and_the_action_stays_usable() {
    let (logs, _subscriber) = kxed_core::testing::CapturedLogs::install();
    let (runtime, _) = runtime("nowhere");
    let page = runtime
        .test("/channels/7", Viewer::anonymous())
        .await
        .unwrap();
    let (header, body) = split(page.html());
    assert!(!header.contains(&method("probe")), "{header}");
    let action = body.find(&method("probe")).expect("action after content");
    assert!(body.find("plain").expect("content") < action, "{body}");
    let logged = logs.containing(UNPLACED);
    assert!(logged.iter().any(|event| event["section"] == "links"));
    assert!(logged.iter().any(|event| event["section"] == "settings"));
}

/// 分节在没打开的页签里，或随记录隐藏时，动作跟着分节走，不算放错地方。
#[tokio::test]
async fn a_section_that_is_not_on_screen_hides_its_actions_without_an_error() {
    let (logs, _subscriber) = kxed_core::testing::CapturedLogs::install();
    for place in ["tabs", "hidden"] {
        let (runtime, _) = runtime(place);
        let page = runtime
            .test("/channels/7", Viewer::anonymous())
            .await
            .unwrap();
        assert!(!page.html().contains(&method("probe")), "{place}");
    }
    let (runtime, _) = runtime("tabs");
    let page = runtime
        .test("/channels/7?tab=links", Viewer::anonymous())
        .await
        .unwrap();
    assert!(page.html().contains(&method("probe")), "{}", page.html());
    assert!(logs.containing(UNPLACED).is_empty());
}

#[tokio::test]
async fn the_edit_page_leaves_section_actions_out() {
    let (runtime, _) = runtime("detail");
    let page = runtime
        .test("/channels/7/edit", Viewer::anonymous())
        .await
        .unwrap();
    assert!(page.html().contains(&method("disable")));
    assert!(!page.html().contains(&method("probe")));
}

#[test]
#[should_panic(expected = "in_detail_section() only applies to ActionScope::Record")]
fn in_detail_section_on_a_page_action_fails_loud() {
    let _ = ResourceAction::page("sync").in_detail_section("links");
}
