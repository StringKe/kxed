use kxed_core::command::{Output, ParsedArgs, command_registrations};
pub use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::settings::{FeatureRollout, SettingsPlugin};

#[path = "../../common/settings_harness.rs"]
mod settings_harness;

pub use settings_harness::{
    assert_missing_audit_table, audited, command_process, reset, seaorm, serving, sqlite,
    start_error, until_async,
};

const SUITE: &str = "features";

/// 测试共用的三个开关：`beta` 按 10% 放量，`launched` 全部打开，`dark` 全部关闭。
pub fn declared() -> SettingsPlugin {
    SettingsPlugin::new()
        .with_feature("beta", FeatureRollout::percent(10))
        .with_feature("launched", FeatureRollout::all())
        .with_feature("dark", FeatureRollout::none())
}

pub async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (registration.parse)(args).unwrap();
    (registration.run)(parsed, ctx.clone()).await
}

pub fn args(pairs: &[(&'static str, &str)]) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    for &(name, value) in pairs {
        args.push(name, value);
    }
    args
}
