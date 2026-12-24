use super::{check_name, check_scope, FeatureSnapshot, Overrides};
use crate::settings::flags::store::OverrideRow;
use crate::settings::{FeatureRollout, SettingsPlugin};
use std::collections::HashMap;

fn row(feature: &str, scope: &str, active: bool) -> OverrideRow {
    OverrideRow {
        feature: feature.to_owned(),
        scope: scope.to_owned(),
        active,
    }
}

#[test]
fn a_scope_override_beats_the_global_one() {
    let overrides = Overrides::from_rows(vec![row("beta", "", true), row("beta", "user:7", false)]);
    assert_eq!(overrides.resolve("beta", Some("user:7")), Some(false));
    assert_eq!(overrides.resolve("beta", Some("user:8")), Some(true));
    assert_eq!(overrides.resolve("beta", None), Some(true));
    assert_eq!(overrides.resolve("other", Some("user:7")), None);
}

#[test]
fn names_and_scopes_are_bounded() {
    assert!(check_name("billing-v2").is_ok());
    assert!(check_name(&"a".repeat(64)).is_ok());
    for bad in ["", "Billing", "billing v2", "billing/v2", &"a".repeat(65)] {
        assert!(check_name(bad).is_err(), "{bad}");
    }
    assert!(check_scope("user:7").is_ok());
    assert!(check_scope(&format!("{}:{}", "g".repeat(64), "s".repeat(256))).is_ok());
    assert!(check_scope("").is_err());
    assert!(check_scope(&"s".repeat(322)).is_err());
}

#[test]
fn feature_snapshot_reads_declared_defaults_updates_and_unknown_flags() {
    let plugin = SettingsPlugin::new()
        .with_feature("sso_strict_origin", FeatureRollout::all())
        .with_feature("iam_realtime_invalidate", FeatureRollout::none())
        .with_feature("gradual_rollout", FeatureRollout::percent(50));
    let snapshot = plugin.snapshot();

    assert!(snapshot.is_enabled_sync("sso_strict_origin"));
    assert!(!snapshot.is_enabled_sync("iam_realtime_invalidate"));
    assert!(!snapshot.is_enabled_sync("gradual_rollout"));
    assert!(!snapshot.is_enabled_sync("unknown_flag"));

    let clone = snapshot.clone();
    snapshot.replace(HashMap::from([
        ("sso_strict_origin".to_owned(), false),
        ("iam_realtime_invalidate".to_owned(), true),
    ]));
    assert!(!clone.is_enabled_sync("sso_strict_origin"));
    assert!(clone.is_enabled_sync("iam_realtime_invalidate"));
    assert!(!clone.is_enabled_sync("unknown_flag"));

    let empty = FeatureSnapshot::default();
    assert!(!empty.is_enabled_sync("anything"));
}

#[test]
fn features_is_empty_and_declared_len_reflect_declared_flags() {
    use super::{DeclaredFeature, Features};
    use crate::settings::flags::store::{FeatureFlagStore, FeatureOverrideRow, FeatureStoreFuture};
    use crate::settings::FeatureMeta;
    use std::sync::Arc;

    struct NoopStore;
    impl FeatureFlagStore for NoopStore {
        fn load(
            &self,
        ) -> FeatureStoreFuture<'_, Result<Vec<FeatureOverrideRow>, crate::settings::FeaturesError>>
        {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn write(
            &self,
            _: &str,
            _: &str,
            _: bool,
        ) -> FeatureStoreFuture<'_, Result<(), crate::settings::FeaturesError>> {
            Box::pin(async { Ok(()) })
        }
        fn remove(
            &self,
            _: &str,
            _: &str,
        ) -> FeatureStoreFuture<'_, Result<bool, crate::settings::FeaturesError>> {
            Box::pin(async { Ok(false) })
        }
    }

    let empty = Features::new(
        HashMap::new(),
        Arc::new(NoopStore),
        FeatureSnapshot::default(),
    );
    assert!(empty.is_empty());
    assert_eq!(empty.declared_len(), 0);

    let mut declared = HashMap::new();
    declared.insert(
        Arc::from("beta"),
        DeclaredFeature {
            rollout: FeatureRollout::none(),
            meta: FeatureMeta::default(),
        },
    );
    let populated = Features::new(declared, Arc::new(NoopStore), FeatureSnapshot::default());
    assert!(!populated.is_empty());
    assert_eq!(populated.declared_len(), 1);
}
