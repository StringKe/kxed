use crate::fly::panel::{Panel, PanelAccess, PanelDefaults};
use crate::fly::resource::{
    RecordTrail, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::{Infolist, LivecellRuntime, Schema, TextEntry, TextInput, Viewer};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone)]
struct Orders;

impl ResourceContract for Orders {
    type Id = usize;
    type Record = Value;

    fn label() -> String {
        String::from("Order")
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/orders")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }

    fn infolist(record: &Value) -> Infolist {
        let list = Infolist::make(record.clone()).entry(TextEntry::make("name"));
        if record["name"] == "own-time" {
            list.entry(TextEntry::make("created_at").label("Placed at"))
        } else {
            list
        }
    }

    async fn access(
        &self,
        _: &Viewer,
        _: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, id: &usize) -> Result<Value, ResourceError> {
        let at = "2026-12-23T01:02:03Z";
        Ok(match id {
            0 => json!({
                "id": 0, "name": "edited",
                "created_at": at, "created_by_type": "system", "created_by_id": 0,
                "updated_at": at, "updated_by_type": "employee", "updated_by_id": 7,
                "deleted_at": null, "deleted_by_type": null, "deleted_by_id": null,
            }),
            1 => json!({
                "id": 1, "name": "gone",
                "created_at": at, "created_by_type": null, "created_by_id": null,
                "updated_at": at, "updated_by_type": "employee", "updated_by_id": 404,
                "deleted_at": at, "deleted_by_type": "employee", "deleted_by_id": 7,
            }),
            2 => json!({ "id": 2, "name": "ledger", "created_at": at }),
            _ => json!({ "id": 3, "name": "own-time", "created_at": at, "updated_at": at }),
        })
    }
}

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

fn runtime(defaults: PanelDefaults) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .defaults(defaults)
        .resource(Orders)
        .register(&runtime)
        .expect("register panel");
    runtime
}

fn with_trail() -> PanelDefaults {
    PanelDefaults::new().record_trail(RecordTrail::new(|pairs: Vec<(String, String)>| async {
        pairs
            .into_iter()
            .filter(|(_, id)| id == "7")
            .map(|pair| (pair, String::from("Ada")))
            .collect::<HashMap<_, _>>()
    }))
}

#[tokio::test]
async fn detail_shows_who_created_and_updated_the_record() {
    let runtime = runtime(with_trail());
    let mut page = runtime
        .test("/admin/orders/0", Viewer::authenticated("owner"))
        .await
        .expect("view");
    assert_eq!(
        trail_line(page.html()).as_deref(),
        Some("Created by the system at 2026-12-23 01:02, Updated by Ada at 2026-12-23 01:02")
    );
    let html = page.html();
    assert!(
        html.contains("datetime=\"2026-12-23T01:02Z\"")
            && html.find("Updated by Ada") < html.find("kxed-infolist"),
        "{html}"
    );

    page.navigate("/admin/orders/1").await.expect("deleted");
    assert_eq!(
        trail_line(page.html()).as_deref(),
        Some(
            "Created by the system at 2026-12-23 01:02, \
             Updated by Unknown account (404) at 2026-12-23 01:02, \
             Deleted by Ada at 2026-12-23 01:02"
        )
    );
}

/// 标题下那一行的纯文字，没有这一行时为 None。
fn trail_line(html: &str) -> Option<String> {
    let html = crate::fly::strip_kx_anchors(html);
    let (_, rest) = html.split_once("<p class=\"kxed-resource-page-subheading\">")?;
    let (line, _) = rest.split_once("</p>")?;
    let text = line
        .split('<')
        .map(|part| part.split_once('>').map_or(part, |(_, text)| text))
        .collect();
    Some(text)
}

#[tokio::test]
async fn missing_moments_and_times_the_resource_already_shows_are_left_out() {
    let runtime = runtime(with_trail());
    let mut page = runtime
        .test("/admin/orders/2", Viewer::authenticated("owner"))
        .await
        .expect("ledger");
    assert_eq!(
        trail_line(page.html()).as_deref(),
        Some("Created at 2026-12-23 01:02")
    );

    page.navigate("/admin/orders/3").await.expect("own time");
    page.assert_see("Placed at");
    assert_eq!(
        trail_line(page.html()).as_deref(),
        Some("Updated at 2026-12-23 01:02")
    );
}

#[tokio::test]
async fn panels_without_the_setting_render_no_trail() {
    let runtime = runtime(PanelDefaults::new());
    let page = runtime
        .test("/admin/orders/0", Viewer::authenticated("owner"))
        .await
        .expect("view");
    page.assert_see("edited");
    assert_eq!(trail_line(page.html()), None);
}
