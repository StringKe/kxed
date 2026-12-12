//! SDUI 入口（`Schema::bind`、字段 `remote`、`Action::run`）在页面注册时自动登记字面量 procedure 名字：页面不写 `procedure_uses()`，名字写错或 kind 不符也让 `LivecellPlugin::build` 以配置错误失败。
#![cfg(feature = "livecell-sdui")]

use kxed_core::testing::{PluginHarness, PluginHarnessError, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::livecell::sdui::{Action, ActionSet, Schema, SchemaRender, Select};
use kxed_plugins::livecell::{LiveComponent, LivecellPlugin, RenderCtx, RenderSink};
use kxed_runtime::procedure::{mutation, query};
use serde_json::json;

#[derive(Debug, serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
struct Word {
    #[garde(length(min = 1))]
    word: String,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
struct Echo {
    word: String,
}

#[query(name = "lc.sdui.lookup", public)]
async fn lookup(_ctx: &AppCtx, input: Word) -> Result<Echo, AppErr> {
    Ok(Echo { word: input.word })
}

#[mutation(name = "lc.sdui.save", public)]
async fn save(_ctx: &AppCtx, input: Word) -> Result<Echo, AppErr> {
    Ok(Echo { word: input.word })
}

async fn boot(plugin: LivecellPlugin) -> Result<RunningPluginHarness, PluginHarnessError> {
    PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(plugin)
        .boot()
        .await
}

async fn build_failure(plugin: LivecellPlugin) -> String {
    let error = boot(plugin).await.err().expect("the build fails closed");
    assert!(error.is_configuration(), "{error}");
    error.to_string()
}

/// 表单绑定了 query，页面没有手写任何清单。
struct BoundToQuery;

impl LiveComponent for BoundToQuery {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(Schema::bind(lookup), sink);
    }
}

/// 字段的远程选项取自 mutation。
struct OptionsFromMutation;

impl LiveComponent for OptionsFromMutation {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(
            Schema::new().component(Select::make("word").remote(save)),
            sink,
        );
    }
}

/// 动作在构造函数里装配，渲染里不出现，只靠构造时登记。
struct ActionOnQuery {
    actions: ActionSet,
}

impl Default for ActionOnQuery {
    fn default() -> Self {
        Self {
            actions: ActionSet::new().page(Action::make("look").run(lookup)),
        }
    }
}

impl LiveComponent for ActionOnQuery {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(self.actions.page_actions(), sink);
    }
}

struct Correct;

impl LiveComponent for Correct {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(
            Schema::bind(save).component(Select::make("word").remote(lookup)),
            sink,
        );
    }
}

struct Misspelled;

impl LiveComponent for Misspelled {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(Schema::bind("lc.sdui.sav"), sink);
    }
}

#[tokio::test]
async fn a_form_bound_to_a_query_through_schema_bind_fails_the_build() {
    let plugin = LivecellPlugin::new()
        .page("/bound", || BoundToQuery)
        .unwrap();
    let message = build_failure(plugin).await;
    assert!(
        message.contains("page /bound")
            && message.contains("lc.sdui.lookup")
            && message.contains("not a Mutation"),
        "{message}"
    );
}

#[tokio::test]
async fn a_remote_field_pointing_at_a_mutation_fails_the_build() {
    let plugin = LivecellPlugin::new()
        .page("/options", || OptionsFromMutation)
        .unwrap();
    let message = build_failure(plugin).await;
    assert!(
        message.contains("page /options")
            && message.contains("lc.sdui.save")
            && message.contains("not a Query"),
        "{message}"
    );
}

#[tokio::test]
async fn an_action_run_on_a_query_fails_the_build() {
    let plugin = LivecellPlugin::new()
        .page("/action", ActionOnQuery::default)
        .unwrap();
    let message = build_failure(plugin).await;
    assert!(
        message.contains("page /action")
            && message.contains("lc.sdui.lookup")
            && message.contains("not a Mutation"),
        "{message}"
    );
}

#[tokio::test]
async fn a_misspelled_literal_name_fails_the_build() {
    let plugin = LivecellPlugin::new()
        .page("/misspelled", || Misspelled)
        .unwrap();
    let message = build_failure(plugin).await;
    assert!(
        message.contains("lc.sdui.sav") && message.contains("no procedure has this name"),
        "{message}"
    );
}

#[tokio::test]
async fn a_page_with_matching_kinds_boots() {
    let plugin = LivecellPlugin::new().page("/ok", || Correct).unwrap();
    let mut running = boot(plugin).await.unwrap();
    running.shutdown().await.unwrap();
}
