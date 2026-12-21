//! 运行期设置与特性开关变更的标准脱敏事件与进程内/跨节点广播总线。

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;

#[cfg(any(feature = "domain-events", feature = "i18n-db"))]
use std::sync::{PoisonError, RwLock};

/// 进程内事件广播通道的默认有界容量。
pub const DEFAULT_EVENT_CHANNEL_CAPACITY: usize = 256;

/// 特性开关覆盖变更动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureFlagChangeAction {
    Enabled,
    Disabled,
    Reset,
}

/// 设置组保存成功后发出的脱敏变更事件；仅含组名、变更字段名列表、版本号与操作者标识，严禁携带配置值。
#[cfg_attr(
    any(feature = "domain-events", feature = "i18n-db"),
    kxed_runtime::event::event(name = "kxed.settings.setting_changed")
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingChangedEvent {
    pub group: String,
    pub changed_keys: Vec<String>,
    pub version: i64,
    pub actor: String,
    pub occurred_at_ms: i64,
}

/// 特性开关覆盖变更后发出的脱敏事件；仅含开关名、作用域、变更动作与操作者标识。
#[cfg_attr(
    any(feature = "domain-events", feature = "i18n-db"),
    kxed_runtime::event::event(name = "kxed.settings.feature_flag_changed")
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureFlagChangedEvent {
    pub flag: String,
    pub scope: Option<String>,
    pub action: FeatureFlagChangeAction,
    pub actor: String,
    pub occurred_at_ms: i64,
}

/// 进程内广播通道承载的统一脱敏变更事件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SettingsChangeEvent {
    Setting(SettingChangedEvent),
    FeatureFlag(FeatureFlagChangedEvent),
}

struct SettingsEventBusInner {
    sender: broadcast::Sender<SettingsChangeEvent>,
    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    runtime_events: RwLock<Option<Arc<kxed_runtime::event::EventService>>>,
}

/// 进程内设置与特性开关变更广播总线；未接入 `EventPlugin` 时仍正常向进程内订阅方推送。
#[derive(Clone)]
pub struct SettingsEventBus {
    inner: Arc<SettingsEventBusInner>,
}

impl Default for SettingsEventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SettingsEventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsEventBus")
            .field("receiver_count", &self.inner.sender.receiver_count())
            .finish_non_exhaustive()
    }
}

impl SettingsEventBus {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_EVENT_CHANNEL_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(1));
        Self {
            inner: Arc::new(SettingsEventBusInner {
                sender,
                #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
                runtime_events: RwLock::new(None),
            }),
        }
    }

    /// 订阅进程内设置组与特性开关的脱敏变更事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<SettingsChangeEvent> {
        self.inner.sender.subscribe()
    }

    /// 当前活跃的进程内订阅者数量。
    pub fn subscriber_count(&self) -> usize {
        self.inner.sender.receiver_count()
    }

    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    pub(crate) fn bind_event_service(&self, service: Arc<kxed_runtime::event::EventService>) {
        *self
            .inner
            .runtime_events
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(service);
    }

    pub(crate) fn publish_setting_changed(
        &self,
        group: &str,
        changed_keys: Vec<String>,
        version: i64,
    ) {
        let event = SettingChangedEvent {
            group: group.to_owned(),
            changed_keys,
            version,
            actor: current_actor_label(),
            occurred_at_ms: kxed_utils::time::now_unix_ms_i64(),
        };
        let _ = self
            .inner
            .sender
            .send(SettingsChangeEvent::Setting(event.clone()));
        self.emit_runtime_setting(event);
    }

    pub(crate) fn publish_feature_flag_changed(
        &self,
        flag: &str,
        scope: Option<&str>,
        action: FeatureFlagChangeAction,
    ) {
        let event = FeatureFlagChangedEvent {
            flag: flag.to_owned(),
            scope: scope.map(str::to_owned),
            action,
            actor: current_actor_label(),
            occurred_at_ms: kxed_utils::time::now_unix_ms_i64(),
        };
        let _ = self
            .inner
            .sender
            .send(SettingsChangeEvent::FeatureFlag(event.clone()));
        self.emit_runtime_flag(event);
    }

    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    fn emit_runtime_setting(&self, event: SettingChangedEvent) {
        let service = self
            .inner
            .runtime_events
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(service) = service else {
            return;
        };
        let group = event.group.clone();
        if let Err(reason) = service.emit(event) {
            tracing::warn!(
                target: "kxed::settings",
                %group,
                reason = ?reason,
                "setting change broadcast was not delivered; fallback polling will reconcile"
            );
        }
    }

    #[cfg(not(any(feature = "domain-events", feature = "i18n-db")))]
    fn emit_runtime_setting(&self, _event: SettingChangedEvent) {}

    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    fn emit_runtime_flag(&self, event: FeatureFlagChangedEvent) {
        let service = self
            .inner
            .runtime_events
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(service) = service else {
            return;
        };
        let flag = event.flag.clone();
        if let Err(reason) = service.emit(event) {
            tracing::warn!(
                target: "kxed::settings",
                %flag,
                reason = ?reason,
                "feature flag change broadcast was not delivered; fallback polling will reconcile"
            );
        }
    }

    #[cfg(not(any(feature = "domain-events", feature = "i18n-db")))]
    fn emit_runtime_flag(&self, _event: FeatureFlagChangedEvent) {}
}

fn current_actor_label() -> String {
    let actor = kxed_core::audit::current_actor();
    match actor.id() {
        Some(id) => format!("{}:{id}", actor.actor_type()),
        None => actor.actor_type().to_owned(),
    }
}

#[cfg(any(feature = "domain-events", feature = "i18n-db"))]
#[kxed_runtime::event::on(SettingChangedEvent, every_process)]
async fn reload_settings_on_change(ctx: &kxed_core::AppCtx, event: SettingChangedEvent) {
    let Some(groups) = ctx.state::<crate::settings::groups::handle::Groups>() else {
        return;
    };
    if let Err(error) = groups.refresh().await {
        tracing::warn!(
            target: "kxed::settings",
            group = %event.group,
            version = event.version,
            %error,
            "failed to reload settings after cluster broadcast"
        );
    }
}

#[cfg(any(feature = "domain-events", feature = "i18n-db"))]
#[kxed_runtime::event::on(FeatureFlagChangedEvent, every_process)]
async fn reload_features_on_change(ctx: &kxed_core::AppCtx, event: FeatureFlagChangedEvent) {
    let Some(features) = ctx.state::<crate::settings::flags::Features>() else {
        return;
    };
    if let Err(error) = features.refresh().await {
        tracing::warn!(
            target: "kxed::settings",
            flag = %event.flag,
            %error,
            "failed to reload feature overrides after cluster broadcast"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::audit::{within_actor, Actor};

    #[tokio::test]
    async fn bus_broadcasts_redacted_setting_and_flag_events_without_event_plugin() {
        let bus = SettingsEventBus::new();
        let mut rx = bus.subscribe();
        let actor = Actor::new("user", "ops-7").unwrap();
        within_actor(actor, async {
            bus.publish_setting_changed("billing", vec!["api_secret".to_owned()], 3);
            bus.publish_feature_flag_changed(
                "billing-v2",
                Some("tenant:acme"),
                FeatureFlagChangeAction::Enabled,
            );
        })
        .await;

        let first = rx.recv().await.expect("setting event");
        let json = serde_json::to_string(&first).unwrap();
        assert!(json.contains("\"billing\""), "{json}");
        assert!(json.contains("\"api_secret\""), "{json}");
        assert!(json.contains("\"user:ops-7\""), "{json}");
        assert!(!json.contains("payload"), "{json}");

        let second = rx.recv().await.expect("flag event");
        match second {
            SettingsChangeEvent::FeatureFlag(evt) => {
                assert_eq!(evt.flag, "billing-v2");
                assert_eq!(evt.scope.as_deref(), Some("tenant:acme"));
                assert_eq!(evt.action, FeatureFlagChangeAction::Enabled);
                assert_eq!(evt.actor, "user:ops-7");
                assert!(evt.occurred_at_ms > 0);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}
