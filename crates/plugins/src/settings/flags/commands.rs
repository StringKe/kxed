//! 运维命令：写入强制打开或关闭的覆盖，或删除覆盖回到声明的放量。服务进程在一个 `settings.refresh_interval` 内读到。

use crate::seaorm::DatabaseCapability;
use crate::settings::flags::handle::check_scope;
use crate::settings::{AppCtxFeatures, Features, FeaturesError, SettingsPlugin};
use kxed_core::command::{usage_error, Cell, Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

kxed_core::command_group!("feature", "Turn declared feature flags on or off");

#[derive(Command)]
#[command(
    name = "feature enable",
    owners = [SettingsPlugin],
    about = "Force a declared feature on for every scope, or only for --scope",
    long_about = "The override wins over the rollout declared in code; a scope override wins over the global one. Serving processes pick it up within settings.refresh_interval."
)]
struct FeatureEnable {
    #[arg(help = "Feature name declared with SettingsPlugin::with_feature")]
    feature: String,
    #[arg(
        long,
        help = "Only for this scope, such as user:42; without it the override applies to every scope"
    )]
    scope: Option<String>,
    #[arg(help = "Preview the feature override without writing to storage")]
    dry_run: bool,
}

impl Command for FeatureEnable {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set(ctx, self.feature, self.scope, true, self.dry_run).await
    }
}

#[derive(Command)]
#[command(
    name = "feature disable",
    owners = [SettingsPlugin],
    about = "Force a declared feature off for every scope, or only for --scope",
    long_about = "The override wins over the rollout declared in code; a scope override wins over the global one. Serving processes pick it up within settings.refresh_interval."
)]
struct FeatureDisable {
    #[arg(help = "Feature name declared with SettingsPlugin::with_feature")]
    feature: String,
    #[arg(
        long,
        help = "Only for this scope, such as user:42; without it the override applies to every scope"
    )]
    scope: Option<String>,
    #[arg(help = "Preview the feature override without writing to storage")]
    dry_run: bool,
}

impl Command for FeatureDisable {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set(ctx, self.feature, self.scope, false, self.dry_run).await
    }
}

/// 删掉的可能是紧急关闭的覆盖，删除后放量回到代码声明，所以是 `destructive`。
#[derive(Command)]
#[command(
    name = "feature reset",
    owners = [SettingsPlugin],
    destructive,
    about = "Remove the global override of a declared feature, or with --scope only that scope's override, so the rollout declared in code applies again",
    long_about = "Without --scope only the global override is removed and scope overrides stay in force; remove each of them with --scope. The result says whether an override existed. Serving processes pick it up within settings.refresh_interval."
)]
struct FeatureReset {
    #[arg(help = "Feature name declared with SettingsPlugin::with_feature")]
    feature: String,
    #[arg(
        long,
        help = "Only the override of this scope, such as user:42; without it the global override is removed"
    )]
    scope: Option<String>,
    #[arg(help = "Preview whether an override would be removed without modifying storage")]
    dry_run: bool,
}

impl Command for FeatureReset {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        DatabaseCapability::require_shared(ctx)?;
        let features = ctx.features()?;
        if self.dry_run {
            return preview_reset(&features, self.feature, self.scope).await;
        }
        let removed = features
            .reset(&self.feature, self.scope.as_deref())
            .await
            .map_err(usage_or_failure)?;
        let record = Record::new()
            .field("feature", self.feature)
            .field("scope", Cell::opt(self.scope))
            .field("removed", removed);
        Ok(record.into())
    }
}

fn usage_or_failure(error: FeaturesError) -> AppErr {
    match error {
        FeaturesError::UnknownFeature(_) | FeaturesError::InvalidScope(_) => {
            usage_error(error.to_string())
        }
        error => error.into(),
    }
}

/// 覆盖表在 `SeaOrmPlugin` 的库里：内存库上命令进程写的是自己的表，服务进程读不到，所以拒绝。
async fn set(
    ctx: &AppCtx,
    feature: String,
    scope: Option<String>,
    active: bool,
    dry_run: bool,
) -> Result<Output, AppErr> {
    DatabaseCapability::require_shared(ctx)?;
    let features = ctx.features()?;
    if dry_run {
        return preview_set(&features, feature, scope, active).await;
    }
    let written = if active {
        features.enable(&feature, scope.as_deref()).await
    } else {
        features.disable(&feature, scope.as_deref()).await
    };
    written.map_err(usage_or_failure)?;
    let record = Record::new()
        .field("feature", feature)
        .field("scope", Cell::opt(scope))
        .field("active", active);
    Ok(record.into())
}

async fn current_override(
    features: &Features,
    feature: &str,
    scope: Option<&str>,
) -> Result<Option<bool>, AppErr> {
    if let Some(scope) = scope {
        check_scope(scope).map_err(usage_or_failure)?;
    }
    let listed = features.list().await.map_err(usage_or_failure)?;
    let summary = listed
        .into_iter()
        .find(|entry| entry.name == feature)
        .ok_or_else(|| usage_or_failure(FeaturesError::UnknownFeature(feature.to_owned())))?;
    let current = match scope {
        None => summary.global,
        Some(target) => summary
            .scopes
            .into_iter()
            .find(|entry| entry.scope == target)
            .map(|entry| entry.active),
    };
    Ok(current)
}

async fn preview_set(
    features: &Features,
    feature: String,
    scope: Option<String>,
    active: bool,
) -> Result<Output, AppErr> {
    let current = current_override(features, &feature, scope.as_deref()).await?;
    Ok(Record::new()
        .field("dry_run", true)
        .field("feature", feature)
        .field("scope", Cell::opt(scope))
        .field("current_override", Cell::opt(current))
        .field("would_set_active", active)
        .note("dry-run: feature override was not written")
        .into())
}

async fn preview_reset(
    features: &Features,
    feature: String,
    scope: Option<String>,
) -> Result<Output, AppErr> {
    let current = current_override(features, &feature, scope.as_deref()).await?;
    Ok(Record::new()
        .field("dry_run", true)
        .field("feature", feature)
        .field("scope", Cell::opt(scope))
        .field("current_override", Cell::opt(current))
        .field("would_remove", current.is_some())
        .note("dry-run: feature override was not removed")
        .into())
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::{preview_reset, preview_set};
    use crate::settings::flags::handle::{DeclaredFeature, FeatureSnapshot};
    use crate::settings::flags::store::SqlFeatureFlagStore;
    use crate::settings::{FeatureMeta, FeatureRollout, Features, SettingsPlugin};
    use crate::seaorm::sea_orm::{ConnectOptions, Database};
    use crate::seaorm::sea_orm_migration::SchemaManager;
    use kxed_core::command::{Output, USAGE_CODE};
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn assert_dry_run_note(output: &Output) {
        let notes = match output.body() {
            Output::Record(record) => record.notes(),
            other => panic!("expected record, got {other:?}"),
        };
        assert!(notes.iter().any(|note| note.starts_with("dry-run:")));
    }

    #[tokio::test]
    async fn feature_enable_disable_and_reset_dry_run_do_not_write_overrides() {
        let mut opts = ConnectOptions::new("sqlite::memory:");
        opts.max_connections(1);
        let db = Arc::new(Database::connect(opts).await.unwrap());
        let manager = SchemaManager::new(&*db);
        for migration in SettingsPlugin::migrations() {
            migration.up(&manager).await.unwrap();
        }
        let mut declared = HashMap::new();
        declared.insert(
            Arc::<str>::from("beta"),
            DeclaredFeature {
                rollout: FeatureRollout::none(),
                meta: FeatureMeta::default(),
            },
        );
        let features = Features::new(
            declared,
            Arc::new(SqlFeatureFlagStore::with_default_tables(db)),
            FeatureSnapshot::default(),
        );

        let enable = preview_set(&features, "beta".to_owned(), None, true)
            .await
            .unwrap();
        assert_eq!(enable.to_json()["dry_run"], json!(true));
        assert_eq!(enable.to_json()["would_set_active"], json!(true));
        assert_eq!(
            enable.to_json()["current_override"],
            serde_json::Value::Null
        );
        assert_dry_run_note(&enable);

        let disable = preview_set(
            &features,
            "beta".to_owned(),
            Some("user:7".to_owned()),
            false,
        )
        .await
        .unwrap();
        assert_eq!(disable.to_json()["would_set_active"], json!(false));
        assert_dry_run_note(&disable);

        let reset_empty = preview_reset(&features, "beta".to_owned(), None)
            .await
            .unwrap();
        assert_eq!(reset_empty.to_json()["would_remove"], json!(false));
        assert_dry_run_note(&reset_empty);

        // Storage still has no overrides.
        let list = features.list().await.unwrap();
        assert_eq!(list[0].global, None);
        assert!(list[0].scopes.is_empty());

        // Write one real override, then verify reset --dry-run detects it without removing it.
        features.enable("beta", None).await.unwrap();
        let reset_existing = preview_reset(&features, "beta".to_owned(), None)
            .await
            .unwrap();
        assert_eq!(reset_existing.to_json()["would_remove"], json!(true));
        assert_eq!(reset_existing.to_json()["current_override"], json!(true));
        assert_eq!(features.list().await.unwrap()[0].global, Some(true));

        let unknown = preview_set(&features, "missing".to_owned(), None, true)
            .await
            .unwrap_err();
        assert_eq!(unknown.code(), Some(USAGE_CODE));
    }
}
