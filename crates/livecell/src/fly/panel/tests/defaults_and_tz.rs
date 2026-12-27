use super::{Access, Panel};
use crate::fly::panel::{
    ACTION_SET_TIMEZONE, MemoryTimezoneStore, PaginationMode, PanelDefaults, PanelTableDensity,
    TimezoneSwitcher, ViewerTimezone,
};
use crate::sdui::table::{
    FiltersLayout, SortDirection, TableCapabilities, TableDensity, TableQuery, TableSort,
};
use crate::sdui::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellRuntime, MountCtx, RenderCtx,
    RenderSsr, StreamSpec, TopicMessage, Viewer,
};
use kxed_core::testing::EVENT_LIMIT;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Default)]
struct ContextProbe {
    mounted_density: String,
    mounted_tz: String,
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

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        let defaults = PanelDefaults::current();
        let tz = ViewerTimezone::current();
        format!(
            "mount-density={} render-density={} sort={} trim={} date={} datetime={} mount-tz={} render-tz={}",
            self.mounted_density,
            defaults.current_table_density().as_str(),
            defaults
                .current_default_sort()
                .map_or("none", |s| s.column()),
            defaults.should_trim_text_inputs(),
            defaults.current_date_format(),
            defaults.current_datetime_format(),
            self.mounted_tz,
            tz.as_str(),
        )
    }
}

#[test]
fn panel_defaults_applies_to_table_query_and_trims_inputs() {
    let builtin = PanelDefaults::new();
    assert_eq!(
        builtin.current_default_sort(),
        Some(&TableSort::descending("created_at"))
    );
    assert_eq!(
        PanelDefaults::new()
            .without_default_sort()
            .current_default_sort(),
        None
    );

    let defaults = PanelDefaults::new()
        .compact_tables()
        .cursor_pagination()
        .per_page(50)
        .default_sort_desc("created_at")
        .trim_text_inputs()
        .filters_layout(FiltersLayout::Bar)
        .date_format("YYYY/MM/DD")
        .datetime_format("YYYY/MM/DD HH:mm:ss")
        .timezone("Asia/Shanghai");

    assert_eq!(defaults.current_table_density(), PanelTableDensity::Compact);
    assert_eq!(defaults.current_pagination_mode(), PaginationMode::Cursor);
    assert_eq!(defaults.current_per_page(), 50);
    assert_eq!(defaults.current_filters_layout(), FiltersLayout::Bar);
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

    // 能力门控仅在目标列声明了 sortable 时注入默认排序，无该列的表安全跳过。
    let allowed = TableCapabilities::new().sortable(["created_at"]);
    let gated_hit = defaults.apply_to_table_query_for_capabilities(TableQuery::new(), &allowed);
    assert_eq!(gated_hit.sort(), Some(&TableSort::descending("created_at")));
    let without_col = TableCapabilities::new().sortable(["title"]);
    let gated_skip =
        defaults.apply_to_table_query_for_capabilities(TableQuery::new(), &without_col);
    assert_eq!(gated_skip.sort(), None);
    assert_eq!(gated_skip.per_page(), 50);

    // 显式禁用默认排序时，即使列支持排序也不再注入 PanelDefaults 的默认排序。
    let disabled = defaults
        .apply_to_table_query_for_capabilities(TableQuery::new().without_default_sort(), &allowed);
    assert_eq!(disabled.sort(), None);
    assert_eq!(
        defaults
            .apply_to_table_query(TableQuery::new().without_default_sort())
            .sort(),
        None
    );

    // 显式覆盖的 per_page、排序与密度均不被全局默认值覆盖。
    let explicit = TableQuery::new()
        .with_per_page(100)
        .with_sort(crate::sdui::table::TableSort::ascending("updated_at"))
        .with_density(TableDensity::Large);
    let merged = defaults.apply_to_table_query(explicit);
    assert_eq!(merged.per_page(), 100);
    assert_eq!(merged.sort().unwrap().column(), "updated_at");
    assert_eq!(merged.density(), Some(TableDensity::Large));

    // 空日期格式被安全忽略，保留原默认值。
    let sanitized = PanelDefaults::new().date_format("").datetime_format("   ");
    assert_eq!(sanitized.current_date_format(), "YYYY-MM-DD");
    assert_eq!(sanitized.current_datetime_format(), "YYYY-MM-DD HH:mm");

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
                .date_format("YYYY/MM/DD")
                .datetime_format("YYYY/MM/DD HH:mm:ss")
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
            "mount-density=compact render-density=compact sort=created_at trim=true date=YYYY/MM/DD datetime=YYYY/MM/DD HH:mm:ss mount-tz=UTC render-tz=UTC"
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

/// 首轮后台加载、加载结果交付、之后的事件与事件启动的流各记一次当时读到的时区与默认密度。
struct LoadProbe {
    loaded: String,
    delivered: String,
    refreshed: String,
    streamed: tokio::sync::mpsc::UnboundedSender<String>,
}

fn panel_reading() -> String {
    format!(
        "{} {}",
        ViewerTimezone::current(),
        PanelDefaults::current().current_table_density().as_str()
    )
}

impl LiveComponent for LoadProbe {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.load_async("reading", async { panel_reading() });
        Ok(())
    }

    async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.loaded = message.decode()?;
        self.delivered = panel_reading();
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.refreshed = panel_reading();
        let streamed = self.streamed.clone();
        ctx.start_stream(StreamSpec::new(
            "reading",
            futures_util::stream::once(async move {
                let _ = streamed.send(panel_reading());
                Ok(serde_json::Value::Null)
            }),
        ));
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        format!(
            "loaded=[{}] delivered=[{}] refreshed=[{}]",
            self.loaded, self.delivered, self.refreshed
        )
    }
}

#[tokio::test]
async fn background_loads_read_the_same_timezone_and_defaults_as_later_events() {
    let runtime = LivecellRuntime::default();
    let (streamed, mut readings) = tokio::sync::mpsc::unbounded_channel();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .defaults(PanelDefaults::new().compact_tables())
        .timezone_switcher(TimezoneSwitcher::new())
        .page("/load", "Load", move || LoadProbe {
            loaded: String::new(),
            delivered: String::new(),
            refreshed: String::new(),
            streamed: streamed.clone(),
        })
        .register(&runtime)
        .expect("register panel");
    let mut page = runtime
        .test(
            "/admin/load?tz=Asia%2FShanghai",
            Viewer::authenticated("alice"),
        )
        .await
        .expect("mount probe");
    page.wait_loaded(EVENT_LIMIT)
        .await
        .assert_see("loaded=[Asia/Shanghai compact] delivered=[Asia/Shanghai compact]");
    page.call("refresh", []).await.expect("refresh");
    page.assert_see("refreshed=[Asia/Shanghai compact]");
    let streamed = tokio::time::timeout(EVENT_LIMIT, readings.recv()).await;
    assert_eq!(
        streamed.expect("stream runs").as_deref(),
        Some("Asia/Shanghai compact")
    );
}

#[test]
fn timezone_switcher_from_config_normalizes_aliases_and_deduplicates() {
    use crate::fly::panel::TimezoneConfig;

    let default_switcher =
        TimezoneSwitcher::from_config(TimezoneConfig::default()).expect("default config");
    assert_eq!(default_switcher.current_default_timezone().as_str(), "UTC");
    assert!(
        default_switcher
            .current_options()
            .iter()
            .any(|opt| opt.iana() == "UTC" && opt.is_pinned())
    );

    let custom = TimezoneSwitcher::from_config(
        TimezoneConfig::new()
            .default_timezone("PRC")
            .pinned_timezones(["Asia/Calcutta", "PRC", "Asia/Shanghai", "GMT", "US/Eastern"]),
    )
    .expect("alias config");
    assert_eq!(custom.current_default_timezone().as_str(), "Asia/Shanghai");

    let pinned: Vec<&str> = custom
        .current_options()
        .iter()
        .filter(|opt| opt.is_pinned())
        .map(|opt| opt.iana())
        .collect();
    assert_eq!(
        pinned,
        vec!["Asia/Kolkata", "Asia/Shanghai", "UTC", "America/New_York"]
    );

    // 默认时区不在 pinned_timezones 中时也自动纳入置顶候选，确保可切回。
    let auto_pin_default = TimezoneSwitcher::from_config(
        TimezoneConfig::new()
            .default_timezone("Asia/Singapore")
            .pinned_timezones(["UTC"]),
    )
    .expect("auto pin default");
    assert_eq!(
        auto_pin_default.current_default_timezone().as_str(),
        "Asia/Singapore"
    );
    assert!(
        auto_pin_default
            .current_options()
            .iter()
            .any(|opt| opt.iana() == "Asia/Singapore" && opt.is_pinned())
    );

    // 非法 IANA 标识在 default_timezone 与 pinned_timezones 中均被拒绝。
    assert!(
        TimezoneSwitcher::from_config(TimezoneConfig::new().default_timezone("Mars/Olympus"))
            .is_err()
    );
    assert!(
        TimezoneSwitcher::from_config(
            TimezoneConfig::new().pinned_timezones(["UTC", "Invalid/Zone"])
        )
        .is_err()
    );
}

#[tokio::test]
async fn panel_inherits_timezone_switcher_from_access_and_allows_override() {
    use crate::fly::panel::{PanelAccess, TimezoneConfig};

    struct ConfiguredAccess(TimezoneSwitcher);

    impl PanelAccess for ConfiguredAccess {
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
            Ok(true)
        }

        fn timezone_switcher(&self) -> Option<TimezoneSwitcher> {
            Some(self.0.clone())
        }
    }

    let inherited = TimezoneSwitcher::from_config(
        TimezoneConfig::new()
            .default_timezone("PRC")
            .pinned_timezones(["PRC", "UTC"]),
    )
    .expect("switcher");
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(ConfiguredAccess(inherited)))
        .page("/probe", "Probe", ContextProbe::default)
        .register(&runtime)
        .expect("register inherited panel");

    let page = runtime
        .test("/admin/probe", Viewer::authenticated("alice"))
        .await
        .expect("mount inherited panel");
    let html = page.html();
    assert!(
        html.contains("mount-tz=Asia/Shanghai render-tz=Asia/Shanghai"),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-timezone=\"Asia/Shanghai\""),
        "{html}"
    );

    // 显式调用 Panel::timezone_switcher 覆盖继承配置。
    let override_runtime = LivecellRuntime::default();
    let base =
        TimezoneSwitcher::from_config(TimezoneConfig::new().default_timezone("Asia/Shanghai"))
            .expect("base switcher");
    let explicit =
        TimezoneSwitcher::from_config(TimezoneConfig::new().default_timezone("Asia/Tokyo"))
            .expect("explicit switcher");
    Panel::new("admin", "/admin", Arc::new(ConfiguredAccess(base)))
        .timezone_switcher(explicit)
        .page("/probe", "Probe", ContextProbe::default)
        .register(&override_runtime)
        .expect("register override panel");

    let overridden = override_runtime
        .test("/admin/probe", Viewer::authenticated("alice"))
        .await
        .expect("mount override panel");
    assert!(
        overridden
            .html()
            .contains("mount-tz=Asia/Tokyo render-tz=Asia/Tokyo"),
        "{}",
        overridden.html()
    );
}

#[test]
fn timezone_switcher_from_config_or_default_falls_back_gracefully() {
    use crate::fly::panel::TimezoneConfig;

    let none_switcher = TimezoneSwitcher::from_config_or_default::<TimezoneConfig>(None);
    assert_eq!(none_switcher.current_default_timezone().as_str(), "UTC");

    let valid = TimezoneConfig::new()
        .default_timezone("Asia/Shanghai")
        .pinned_timezones(["Asia/Shanghai", "UTC"]);
    let configured = TimezoneSwitcher::from_config_or_default(Some(&valid));
    assert_eq!(
        configured.current_default_timezone().as_str(),
        "Asia/Shanghai"
    );

    let invalid = TimezoneConfig::new().default_timezone("Invalid/Timezone");
    let fallback = TimezoneSwitcher::from_config_or_default(Some(invalid));
    assert_eq!(fallback.current_default_timezone().as_str(), "UTC");
}
