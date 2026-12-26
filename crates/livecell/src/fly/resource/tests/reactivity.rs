//! 字段自声明联动进阶验收：
//! 1. `depends_on` 精准剔除被依赖字段而不影响无关本地选择字段；
//! 2. 带表单状态的 `Select::remote_options` 搜索 + 依赖变更后旧值有效保留、无效清理 + 提交时服务端复核非法组合。

use super::derived::field_errors;
use crate::fly::resource::{
    ACTION_SAVE, CreatePage, EditPage, FormScope, ListPage, ResourceAccess, ResourceContract,
    ResourceError, ResourceRoutes,
};
use crate::sdui::{
    LivecellRuntime, MemoryRecords, RecordPage, RecordSource, RemoteOptionsPage,
    RemoteOptionsQuery, Rule, Schema, Select, SelectOption, TableQuery, TextInput, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct MarketBindings {
    saved: Arc<Mutex<Vec<Value>>>,
}

fn sites_for_market(market: &str) -> Vec<(&'static str, &'static str)> {
    match market {
        "us" => vec![
            ("shared", "Shared Hub"),
            ("us_east", "US East"),
            ("us_west", "US West"),
        ],
        "eu" => vec![("shared", "Shared Hub"), ("eu_west", "EU West")],
        _ => Vec::new(),
    }
}

fn market_schema() -> Schema {
    Schema::new()
        .component(
            Select::make("market_id")
                .label("市场")
                .options([SelectOption::new("us", "US"), SelectOption::new("eu", "EU")])
                .required(),
        )
        .component(
            Select::make("site_id")
                .label("站点")
                .depends_on(["market_id"])
                .clear_when_not_in_options()
                .remote_options(|query: RemoteOptionsQuery| async move {
                    let market = query.get_str("market_id").unwrap_or_default();
                    let term = query.search.to_lowercase();
                    let options: Vec<_> = sites_for_market(market)
                        .into_iter()
                        .filter(|(_, label)| {
                            term.is_empty() || label.to_lowercase().contains(&term)
                        })
                        .map(|(v, l)| SelectOption::new(v, l))
                        .collect();
                    Ok::<_, ResourceError>(RemoteOptionsPage::new(options, false))
                })
                .rule(Rule::custom(|value, ctx| {
                    let Some(site) = value.and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                        return Ok(());
                    };
                    let market = ctx.get("market_id").and_then(Value::as_str).unwrap_or("");
                    if sites_for_market(market).iter().any(|(v, _)| *v == site) {
                        Ok(())
                    } else {
                        Err("站点不属于当前市场".to_owned())
                    }
                })),
        )
        .component(Select::make("unit").label("单位").options([
            SelectOption::new("pcs", "件"),
            SelectOption::new("box", "箱"),
        ]))
        .component(TextInput::make("note").label("备注"))
}

impl ResourceContract for MarketBindings {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "MarketBinding".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/market-bindings")
    }

    fn form() -> Schema {
        market_schema()
    }

    fn form_for(&self, _scope: FormScope) -> Schema {
        market_schema()
    }

    fn blank_form(&self) -> Value {
        json!({"market_id": "us", "site_id": "", "unit": "pcs"})
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(MemoryRecords::new(vec![
            json!({"id": 1, "market_id": "us", "site_id": "us_east", "unit": "pcs"}),
        ])
        .load(query)
        .await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": 1, "market_id": "us", "site_id": "us_east", "unit": "pcs"}))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        self.saved.lock().unwrap().push(data.clone());
        Ok(1)
    }

    async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
        self.saved.lock().unwrap().push(data.clone());
        Ok(())
    }
}

fn runtime(resource: &MarketBindings) -> LivecellRuntime {
    let routes = MarketBindings::routes();
    let rt = LivecellRuntime::default();
    let l = resource.clone();
    rt.page(routes.index_pattern(), move || ListPage::make(l.clone()))
        .unwrap();
    let c = resource.clone();
    rt.page(routes.create_pattern(), move || CreatePage::make(c.clone()))
        .unwrap();
    let e = resource.clone();
    rt.page(routes.edit_pattern(), move || EditPage::make(e.clone()))
        .unwrap();
    rt
}

fn extract_local_choices(html: &str) -> Vec<String> {
    html.split_once("data-livecell-key=\"lc-local\">")
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .and_then(|(json, _)| serde_json::from_str::<Vec<String>>(json).ok())
        .unwrap_or_default()
}

#[tokio::test]
async fn depends_on_removes_only_depended_field_from_local_choices_and_keeps_unrelated_unit() {
    let resource = MarketBindings::default();
    let rt = runtime(&resource);
    let page = rt
        .test("/market-bindings/create", Viewer::anonymous())
        .await
        .unwrap();
    let local = extract_local_choices(page.html());
    assert!(
        !local.iter().any(|f| f == "market_id"),
        "market_id is depended on by site_id, must not be local: {local:?}"
    );
    assert!(
        local.iter().any(|f| f == "unit"),
        "unrelated unit must stay in lc-local: {local:?}"
    );
}

#[tokio::test]
async fn remote_options_reads_market_context_keeps_valid_selection_and_clears_invalid_one() {
    let resource = MarketBindings::default();
    let rt = runtime(&resource);
    let mut page = rt
        .test("/market-bindings/create", Viewer::anonymous())
        .await
        .unwrap();

    // 按当前 market_id="us" 远程搜索 "west" -> 命中 US West，不含 EU West。
    page.set("field:site_id:search", "west")
        .sync()
        .await
        .unwrap();
    let html = page.html();
    assert!(html.contains("US West"), "{html}");
    assert!(!html.contains("EU West"), "{html}");

    // 选中跨市场共有站点 "shared"，切换 market_id -> "eu"，旧值有效应保留。
    page.set("field:site_id", "shared")
        .set("field:market_id", "eu")
        .sync()
        .await
        .unwrap();
    let saved = page.submit(ACTION_SAVE).await.unwrap();
    assert_eq!(saved.error, None);
    let recorded = resource.saved.lock().unwrap().clone();
    assert_eq!(recorded.last().unwrap()["market_id"], "eu");
    assert_eq!(recorded.last().unwrap()["site_id"], "shared");

    // 编辑页初始为 (us, us_east)，切换为 eu 后 us_east 失效被自动清理。
    let mut edit = rt
        .test("/market-bindings/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    edit.set("field:market_id", "eu").sync().await.unwrap();
    let saved_edit = edit.submit(ACTION_SAVE).await.unwrap();
    assert_eq!(saved_edit.error, None);
    let recorded = resource.saved.lock().unwrap().clone();
    assert_eq!(recorded.last().unwrap()["market_id"], "eu");
    assert_eq!(recorded.last().unwrap()["site_id"], "");
}

#[tokio::test]
async fn server_validation_rejects_forged_cross_market_site_combination() {
    let resource = MarketBindings::default();
    let rt = runtime(&resource);
    let mut page = rt
        .test("/market-bindings/create", Viewer::anonymous())
        .await
        .unwrap();
    // 客户端绕过联动直接伪造 market_id="eu" + site_id="us_east" 提交，服务端校验必须拦截。
    page.set("field:market_id", "eu")
        .set("field:site_id", "us_east")
        .sync()
        .await
        .unwrap();
    let reply = page.submit(ACTION_SAVE).await.unwrap();
    assert_eq!(field_errors(reply), ["site_id"]);
    assert!(resource.saved.lock().unwrap().is_empty());
}
