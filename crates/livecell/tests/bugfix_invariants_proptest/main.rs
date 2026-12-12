#![cfg(feature = "fly")]

use kxed_livecell::fly::account::{
    AbilityOption, ApiTokenError, ApiTokenService, ApiTokenSummary, ApiTokensPage,
    IssueApiTokenRequest, IssuedApiToken, SharedApiTokenService, ACTION_ISSUE,
};
use kxed_livecell::fly::{AccountLinks, Panel, PanelAccess};
use kxed_livecell::sdui::{
    Alert, AlertKind, AppLayout, Badge, Brand, Collapse, CollapsePanel, Color, CustomFilter,
    FilterOption, FiltersLayout, Indicator, MemoryRecords, Navigation, NavigationGroup,
    NavigationItem, NavigationMode, NumberFormatter, PanelLayout, Progress, RingProgress,
    RingSection, Schema, SchemaRender, SecretInput, Section, Select, SelectFilter, SelectOption,
    SemiCircleProgress, Slider, Table, TableQuery, TableState, TextColumn, TextInput, Textarea,
    Viewer, COLLAPSE_FIELD_ROOT, SECRET_EXISTING_SENTINEL, SECTION_FIELD_ROOT,
};
use kxed_livecell::url::is_safe_href;
use kxed_livecell::{
    escape_attr_into, escape_text_into, is_safe_attr_name, ClientKind, ClientMessage,
    ComponentUpdate, LiveComponent, LivecellRuntime, PreEscaped, ProtocolError, RenderCtx,
    RenderSink, PROTOCOL_VERSION,
};
use proptest::prelude::*;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

fn extract_attr_values(html: &str, attr_prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find(attr_prefix) {
        let after = &rest[pos + attr_prefix.len()..];
        let Some(end) = after.find('"') else {
            break;
        };
        out.push(after[..end].to_owned());
        rest = &after[end + 1..];
    }
    out
}

fn region<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html.find(start).expect("region start");
    let rest = &html[from..];
    let len = rest.find(end).expect("region end") + end.len();
    &rest[..len]
}

fn option_pair_strategy() -> impl Strategy<Value = (String, String)> {
    (
        prop_oneof![
            Just("alpha".to_owned()),
            Just("beta".to_owned()),
            Just("gamma".to_owned()),
            "[a-z][a-z0-9_-]{1,8}",
        ],
        "[a-zA-Z0-9 _-]{1,14}",
    )
}

fn unicode_label_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            Just("对象".to_owned()),
            Just("A&B".to_owned()),
            Just("<script>".to_owned()),
            Just("x\"y'z".to_owned()),
            Just("🔍状态".to_owned()),
            "[a-zA-Z0-9_-]{1,6}",
        ],
        1..4,
    )
    .prop_map(|parts| parts.join(" "))
    .prop_filter("non-empty trimmed label", |s| !s.trim().is_empty())
}

fn admin_navigation() -> Navigation {
    Navigation::new()
        .group(NavigationGroup::make("运营").items([
            NavigationItem::make("订单", "/orders"),
            NavigationItem::make("用户", "/admin/users"),
        ]))
        .group(NavigationGroup::make("系统").items([NavigationItem::make("审计", "/admin/audit")]))
}

struct SelectPage {
    static_opts: Vec<(String, String)>,
    async_state: Value,
}

impl LiveComponent for SelectPage {
    fn schema_state(&self) -> Value {
        self.async_state.clone()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let select = Select::make("tenant")
            .options(
                self.static_opts
                    .iter()
                    .map(|(v, l)| SelectOption::new(v.clone(), l.clone())),
            )
            .options_async(|_| async { Ok(Vec::new()) });
        ctx.render(Schema::new().component(select), sink);
    }
}

struct SelectFilterPage {
    table: TableState,
    static_opts: Vec<(String, String)>,
    async_state: Value,
}

impl LiveComponent for SelectFilterPage {
    fn schema_state(&self) -> Value {
        self.async_state.clone()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let filter = SelectFilter::make("status")
            .options(
                self.static_opts
                    .iter()
                    .map(|(v, l)| FilterOption::new(v.clone(), l.clone())),
            )
            .options_async(|_| async { Ok(Vec::new()) });
        ctx.render(
            Table::make(&self.table)
                .column(TextColumn::make("id"))
                .filter(filter),
            sink,
        );
    }
}

struct CustomFilterPage {
    table: TableState,
    label: String,
}

impl LiveComponent for CustomFilterPage {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let outer = self.label.clone();
        let inner = self.label.clone();
        ctx.render(
            Table::make(&self.table)
                .column(TextColumn::make("id"))
                .filters_layout(FiltersLayout::Panel)
                .filter(CustomFilter::bound(outer, ["entity"], move |filter| {
                    Schema::new().component(
                        TextInput::make(filter.field_name("entity")).label(inner.clone()),
                    )
                })),
            sink,
        );
    }
}

struct WorkPage;

impl LiveComponent for WorkPage {
    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("Workbench");
    }
}

#[derive(Clone, Default)]
struct RecordingTokenService {
    paused_reason: Option<String>,
    issued: Arc<Mutex<Vec<IssueApiTokenRequest>>>,
}

impl ApiTokenService for RecordingTokenService {
    async fn list(&self, _viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        Ok(vec![ApiTokenSummary {
            id: "tok-existing".to_owned(),
            name: "Existing bot".to_owned(),
            abilities: vec!["hub:mcp.read".to_owned()],
            created_at: 1_700_000_000,
            last_used_at: None,
            expires_at: 1_700_604_800,
        }])
    }

    async fn issue(
        &self,
        _viewer: &Viewer,
        request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        self.issued.lock().expect("lock").push(request.clone());
        Ok(IssuedApiToken {
            summary: ApiTokenSummary {
                id: "tok-issued".to_owned(),
                name: request.name,
                abilities: request.abilities,
                created_at: 1_700_000_000,
                last_used_at: None,
                expires_at: 1_700_604_800,
            },
            plain_token: "kxed_pat_stub".to_owned(),
        })
    }

    async fn revoke(&self, _viewer: &Viewer, _token_id: &str) -> Result<(), ApiTokenError> {
        Ok(())
    }

    fn token_issuance_paused_reason(&self) -> Option<&str> {
        self.paused_reason.as_deref()
    }
}

struct PropPanelAccess {
    service: RecordingTokenService,
}

impl PanelAccess for PropPanelAccess {
    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, String> {
        Ok(viewer.is_authenticated())
    }

    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: "/account/profile".into(),
            sessions: "/account/sessions".into(),
            logout: "/account/logout".into(),
            tenant: "/account/tenant".into(),
            stop_impersonating: "/account/stop-impersonating".into(),
        })
    }

    fn api_tokens(&self) -> Option<SharedApiTokenService> {
        Some(SharedApiTokenService::new(self.service.clone()))
    }
}

fn unsafe_url_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z0-9()]{1,12}".prop_map(|s| format!("javascript:{s}")),
        "[a-zA-Z0-9()]{1,12}".prop_map(|s| format!("  JaVaScRiPt:{s}")),
        "[a-zA-Z0-9()]{1,12}".prop_map(|s| format!("java\tscript:{s}")),
        "[a-z0-9]{1,10}".prop_map(|s| format!("//{s} evil/path")),
        Just("//".to_owned()),
        "[a-z0-9]{1,10}".prop_map(|s| format!("data:text/html,{s}")),
        "[a-z0-9]{1,10}".prop_map(|s| format!("vbscript:{s}")),
    ]
}

fn safe_url_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-z0-9_-][a-z0-9/_-]{0,13}".prop_map(|path| format!("/{path}")),
        "[a-z0-9-]{2,10}".prop_map(|host| format!("https://{host}.example.com/apps")),
        "[a-z0-9-]{2,10}".prop_map(|host| format!("http://{host}.example.com/apps")),
    ]
}

fn nav_mode_strategy() -> impl Strategy<Value = NavigationMode> {
    prop_oneof![
        Just(NavigationMode::Side),
        Just(NavigationMode::Top),
        Just(NavigationMode::Mix),
    ]
}

fn build_rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("rt")
}

fn extract_non_empty_values(html: &str) -> Vec<String> {
    extract_attr_values(html, "data-kxed-value=\"")
        .into_iter()
        .filter(|v| !v.is_empty())
        .collect()
}

mod sdui_props;
mod security_props;
