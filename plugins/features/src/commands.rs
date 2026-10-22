//! 运维命令：写入强制打开或关闭的覆盖。服务进程在一个 `features.refresh_interval` 内读到。

use crate::{AppCtxFeatures, FeaturesError, FeaturesPlugin};
use kxed_core::command::{usage_error, Cell, Command, Output, Record};
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::DatabaseCapability;

kxed_core::command_group!("feature", "Turn declared feature flags on or off");

#[derive(Command)]
#[command(
    name = "feature enable",
    owners = [FeaturesPlugin],
    about = "Force a declared feature on for every scope, or only for --scope",
    long_about = "The override wins over the rollout declared in code; a scope override wins over the global one. Serving processes pick it up within features.refresh_interval."
)]
struct FeatureEnable {
    #[arg(help = "Feature name declared with FeaturesPlugin::with_feature")]
    feature: String,
    #[arg(
        long,
        help = "Only for this scope, such as user:42; without it the override applies to every scope"
    )]
    scope: Option<String>,
}

impl Command for FeatureEnable {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set(ctx, self.feature, self.scope, true).await
    }
}

#[derive(Command)]
#[command(
    name = "feature disable",
    owners = [FeaturesPlugin],
    about = "Force a declared feature off for every scope, or only for --scope",
    long_about = "The override wins over the rollout declared in code; a scope override wins over the global one. Serving processes pick it up within features.refresh_interval."
)]
struct FeatureDisable {
    #[arg(help = "Feature name declared with FeaturesPlugin::with_feature")]
    feature: String,
    #[arg(
        long,
        help = "Only for this scope, such as user:42; without it the override applies to every scope"
    )]
    scope: Option<String>,
}

impl Command for FeatureDisable {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set(ctx, self.feature, self.scope, false).await
    }
}

/// 覆盖表在 `SeaOrmPlugin` 的库里：内存库上命令进程写的是自己的表，服务进程读不到，所以拒绝。
async fn set(
    ctx: &AppCtx,
    feature: String,
    scope: Option<String>,
    active: bool,
) -> Result<Output, AppErr> {
    DatabaseCapability::require_shared(ctx)?;
    let features = ctx.features()?;
    let written = if active {
        features.enable(&feature, scope.as_deref()).await
    } else {
        features.disable(&feature, scope.as_deref()).await
    };
    match written {
        Ok(()) => {}
        Err(error @ (FeaturesError::UnknownFeature(_) | FeaturesError::InvalidScope(_))) => {
            return Err(usage_error(error.to_string()));
        }
        Err(error) => return Err(error.into()),
    }
    let record = Record::new()
        .field("feature", feature)
        .field("scope", Cell::opt(scope))
        .field("active", active);
    Ok(record.into())
}
