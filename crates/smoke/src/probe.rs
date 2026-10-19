//! `SMOKE_PROBE` 设置时注册的测试 plugin：带一条 plugin 命令、一条声明过的路由与一个 `/stat` 段落，
//! 不注册时三者都不出现。

use kxed::axum::http::Method;
use kxed::config::ConfigRepository;
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed::plugin::{RouteInfo, StatSections};
use kxed::prelude::*;
use kxed::serde_json::json;

pub(crate) const ENV: &str = "SMOKE_PROBE";
const PATH: &str = "/smoke/probe";

pub(crate) struct ProbePlugin;

/// 只在 `ProbePlugin::start` 之后存在：命令读到它，证明命令进程启动了 owner plugin。
struct Probe;

impl Plugin for ProbePlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.provide(Probe)?;
        ctx.require_state::<StatSections>()?
            .register("probe", || json!({ "ready": true }))?;
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            let probe = kxed::axum::routing::get(|| async { "probe" });
            graphs.merge_main(kxed::axum::Router::new().route(PATH, probe))
        })
    }

    fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(vec![RouteInfo::http([Method::GET], PATH)])
    }
}

/// 确认 ProbePlugin 在命令进程里已经启动。
#[derive(Command)]
#[command(name = "probe ping", owners = [ProbePlugin])]
pub(crate) struct Ping {}

impl Command for Ping {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        ctx.require_state::<Probe>()?;
        Ok(Output::text("pong"))
    }
}
