use super::{Access, Panel};
use crate::fly::panel::{
    MemoryTimezoneStore, PaginationMode, PanelDefaults, PanelTableDensity, TimezoneSwitcher,
    ViewerTimezone, ACTION_SET_TIMEZONE,
};
use crate::sdui::table::{SortDirection, TableDensity, TableQuery};
use crate::sdui::{Html, LiveComponent, LiveResult, LivecellRuntime, MountCtx, RenderCtx, Viewer};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

struct ContextProbe {
    mounted_density: String,
    mounted_tz: String,
}

impl Default for ContextProbe {
    fn default() -> Self {
        Self {
            mounted_density: String::new(),
            mounted_tz: String::new(),
        }
    }
}

impl LiveComponent for ContextProbe {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.mounted_density = PanelDefaults::current()
            .current_table_density()
            .as_str()
            .to_owned();
        self.mounted_tz = ViewerTimezone::current().as_str().to_owned();
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        let defaults = PanelDefaults::current();
        let tz = ViewerTimezone::current();
        Html::text(&format!(
            "mount-density={} render-density={} sort={} trim={} mount-tz={} render-tz={}",
            self.mounted_density,
            defaults.current_table_density().as_str(),
            defaults
                .current_default_sort()
                .map_or("none", |s| s.column()),
            defaults.should_trim_text_inputs(),
            self.mounted_tz,
            tz.as_str(),
        ))
    }
}

#[test]
fn panel_defaults_applies_to_table_query_and_trims_inputs() {
    let defaults = PanelDefaults::new()
        .compact_tables()
        .cursor_pagination()
        .per_page(50)
        .default_sort_desc("created_at")
        .trim_text_inputs()
        .date_format("YYYY/MM/DD")
        .datetime_format("YYYY/MM/DD HH:mm:ss")
        .timezone("Asia/Shanghai");

    assert_eq!(defaults.current_table_density(), PanelTableDensity::Compact);
    assert_eq!(defaults.current_pagination_mode(), PaginationMode::Cursor);
    assert_eq!(defaults.current_per_page(), 50);
    assert_eq!(defaults.current_date_format(), "YYYY/MM/DD");
    assert_eq!(defaults.current_datetime_format(), "YYYY/MM/DD HH:mm:ss");
    assert_eq!(defaults.current_timezone(), "Asia/Shanghai");

    let query = defaults.apply_to_table_query(TableQuery::new());
    assert_eq!(query.per_page(), 50);
    assert!(query.uses_cursor());
    assert_eq!(query.density(), Some(TableDensity::Small));
    let sort = query.sort().expect("default sort");
    assert_eq!(sort.column(), "created_at");
    assert_eq!(sort.direction(), SortDirection::Descending);

    // 显式覆盖的排序与密度不被全局默认值覆盖。
    let explicit = TableQuery::new()
        .with_sort(crate::sdui::table::TableSort::ascending("updated_at"))
        .with_density(TableDensity::Large);
    let merged = defaults.apply_to_table_query(explicit);
    assert_eq!(merged.sort().unwrap().column(), "updated_at");
    assert_eq!(merged.density(), Some(TableDensity::Large));

    assert_eq!(defaults.normalize_text("  hello  "), "hello");
    let mut payload = json!({
        "name": "  Alice  ",
        "tags": ["  vip ", "active"],
        "nested": {"note": "  ok\n"}
    });
    defaults.normalize_json_text(&mut payload);
    assert_eq!(payload["name"], "Alice");
    assert_eq!(payload["tags"][0], "vip");
    assert_eq!(payload["nested"]["note"], "ok");
}

#[test]
fn viewer_timezone_validates_iana_and_round_trips_cookie() {
    assert!(ViewerTimezone::new("Asia/Shanghai").is_ok());
    assert!(ViewerTimezone::new("UTC").is_ok());
    assert!(ViewerTimezone::new("").is_err());
    assert!(ViewerTimezone::new("../etc/passwd").is_err());
    assert!(ViewerTimezone::new("Asia/Shanghai; Path=/").is_err());

    let tz = ViewerTimezone::new("Asia/Shanghai").unwrap();
    let header = tz.set_cookie_header();
    assert!(header.contains("kxed_tz=Asia%2FShanghai"), "{header}");
    assert!(header.contains("SameSite=Lax"), "{header}");

    let parsed = ViewerTimezone::from_cookie_header("foo=bar; kxed_tz=Asia%2FShanghai; baz=1")
        .expect("cookie parsed");
    assert_eq!(parsed, tz);

    let with_flags =
        ViewerTimezone::from_cookie_header("flag; ; kxed_tz=Asia%2FShanghai; trailing")
            .expect("cookie parsed after valueless segments");
    assert_eq!(with_flags, tz);
}

#[tokio::test]
async fn panel_propagates_defaults_and_persists_topbar_timezone_switch() {
    let runtime = LivecellRuntime::default();
    let store = Arc::new(MemoryTimezoneStore::new());
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .defaults(
            PanelDefaults::new()
                .compact_tables()
                .default_sort_desc("created_at")
                .trim_text_inputs()
                .timezone("UTC"),
        )
        .timezone_switcher(TimezoneSwitcher::new().store(store.clone()))
        .page("/probe", "Probe", ContextProbe::default)
        .register(&runtime)
        .expect("register panel");

    let alice = Viewer::authenticated("alice");
    let mut test = runtime
        .test("/admin/probe", alice.clone())
        .await
        .expect("mount probe");

    let initial = test.html().to_owned();
    assert!(
        initial.contains(
            "mount-density=compact render-density=compact sort=created_at trim=true mount-tz=UTC render-tz=UTC"
        ),
        "{initial}"
    );
    assert!(initial.contains("data-kxed-tz-clock=\"true\""), "{initial}");
    assert!(
        initial.contains("data-kxed-tz-group=\"pinned\""),
        "{initial}"
    );

    test.call(ACTION_SET_TIMEZONE, vec![json!("Asia/Shanghai")])
        .await
        .expect("switch timezone");

    let switched = test.html().to_owned();
    assert!(switched.contains("render-tz=Asia/Shanghai"), "{switched}");
    assert!(
        switched.contains("data-kxed-timezone=\"Asia/Shanghai\""),
        "{switched}"
    );

    // 切换后已持久化到会话存储，重新打开页面直接读取 Asia/Shanghai。
    let next = runtime
        .test("/admin/probe", alice)
        .await
        .expect("remount probe");
    assert!(
        next.html()
            .contains("mount-tz=Asia/Shanghai render-tz=Asia/Shanghai"),
        "{}",
        next.html()
    );

    // 未保存过偏好的用户通过带前置无值参数的 query 也能解析出时区。
    let query_page = runtime
        .test(
            "/admin/probe?debug&tz=Asia%2FShanghai",
            Viewer::authenticated("bob"),
        )
        .await;
    assert!(query_page.is_err());

    let query_runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .timezone_switcher(TimezoneSwitcher::new())
        .page("/probe", "Probe", ContextProbe::default)
        .register(&query_runtime)
        .expect("register query panel");
    let query_hit = query_runtime
        .test(
            "/admin/probe?debug&&tz=Asia%2FShanghai",
            Viewer::authenticated("alice"),
        )
        .await
        .expect("mount with valueless query flag");
    assert!(
        query_hit
            .html()
            .contains("mount-tz=Asia/Shanghai render-tz=Asia/Shanghai"),
        "{}",
        query_hit.html()
    );
}
