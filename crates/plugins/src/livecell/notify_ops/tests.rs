use super::{NotifyChannelsResource, NotifyDeadLettersResource};
use crate::notify::channel::ChannelRegistry;
use crate::notify::{
    ChannelDelivery, Channels, Notification, NotifyChannel, NotifyConfig, NotifyRelay, NotifyStore,
    Recipient,
};
use crate::seaorm::sea_orm::{ConnectOptions, Database};
use crate::seaorm::sea_orm_migration::SchemaManager;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::{AppCtx, AppErr, GuardName, StatusCode, Uid};
use kxed_livecell::fly::sdui::{Language, Locale, TableQuery, TableSort, Viewer};
use kxed_livecell::fly::{ActionTarget, ResourceContract, ResourceErrorKind};
use serde_json::{Value, json};
use std::sync::Arc;

struct NoopPush;

impl UserPush for NoopPush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

struct AlwaysDeadChannel;

impl NotifyChannel for AlwaysDeadChannel {
    type Error = AppErr;

    async fn deliver(&self, _ctx: &AppCtx, _delivery: &ChannelDelivery) -> Result<(), AppErr> {
        Err(AppErr::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "permanent failure",
        ))
    }
}

struct FailNotice {
    channel: &'static str,
}

impl Notification for FailNotice {
    const NAME: &'static str = "fail_notice";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom(self.channel)
    }

    fn to_database(&self) -> Value {
        json!({})
    }

    fn to_channel(&self, _channel: &str) -> Value {
        json!({ "channel": self.channel })
    }
}

struct AliceNotifyAuthorizer;

impl Authorizer for AliceNotifyAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if request.principal.id() == "alice" {
                Ok(AuthzDecision::allow(vec!["alice-notify".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

fn viewer_named(name: &str) -> Viewer {
    let authorizer: Arc<dyn Authorizer> = Arc::new(AliceNotifyAuthorizer);
    Viewer::authenticated(name)
        .with_tenant("ops")
        .with_principal(PrincipalUid::new("user", name).unwrap())
        .with_authorizer(authorizer)
}

async fn setup_store() -> (Arc<NotifyStore>, NotifyRelay) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Arc::new(Database::connect(options).await.unwrap());
    let manager = SchemaManager::new(&*db);
    for migration in NotifyStore::migrations() {
        migration.up(&manager).await.unwrap();
    }
    let mut registry = ChannelRegistry::default();
    registry.register("sms".to_owned(), AlwaysDeadChannel);
    registry.register("fcm".to_owned(), AlwaysDeadChannel);
    let store = Arc::new(NotifyStore::new(db).with_channels(Arc::new(registry)));
    let relay = NotifyRelay::new(
        store.clone(),
        Arc::new(InstalledUserPush::new(Arc::new(NoopPush))),
        Arc::new(NotifyConfig::default()),
    );
    (store, relay)
}

#[tokio::test]
async fn notify_ops_resources_list_filter_replay_purge_and_enforce_authz() {
    let (store, relay) = setup_store().await;
    let user = Recipient::user_of(GuardName::new("user").unwrap(), "42");
    for _ in 0..2 {
        store
            .notify(&user, FailNotice { channel: "sms" })
            .await
            .unwrap();
    }
    store
        .notify(&user, FailNotice { channel: "fcm" })
        .await
        .unwrap();
    let report = relay.run_once(&AppState::default()).await.unwrap();
    assert_eq!(report.dead_lettered, 3);

    let alice = viewer_named("alice");
    let bob = viewer_named("bob");

    let channels_res = NotifyChannelsResource::from_store(store.clone());
    let dead_res = NotifyDeadLettersResource::from_store(store.clone());

    assert_eq!(
        channels_res
            .list(&bob, &TableQuery::new())
            .await
            .unwrap_err()
            .kind(),
        ResourceErrorKind::Denied
    );
    assert_eq!(
        dead_res
            .list(&bob, &TableQuery::new())
            .await
            .unwrap_err()
            .kind(),
        ResourceErrorKind::Denied
    );

    let page = channels_res
        .list(
            &alice,
            &TableQuery::new().with_sort(TableSort::descending("dead_letters")),
        )
        .await
        .unwrap();
    let rows = page.records();
    assert!(rows.len() >= 2);
    let top = rows[0].clone().into_value();
    assert_eq!(top["channel"], "sms");
    assert_eq!(top["dead_letters"], 2);
    assert!(
        channels_res
            .authorize_action(&alice, "replay_channel", Some(&"sms".to_owned()))
            .await
            .unwrap()
    );
    assert!(
        !channels_res
            .authorize_action(&alice, "replay_channel", Some(&"push".to_owned()))
            .await
            .unwrap()
    );

    let sms_dead = dead_res
        .list(
            &alice,
            &TableQuery::new()
                .cursor_pagination()
                .with_filter("channel", json!("sms")),
        )
        .await
        .unwrap();
    let sms_rows = sms_dead.records();
    assert_eq!(sms_rows.len(), 2);
    let first_id = sms_rows[0].key().to_owned();
    let second_id = sms_rows[1].key().to_owned();

    let found = dead_res.find(&alice, &first_id).await.unwrap();
    assert_eq!(found["channel"], "sms");
    assert_eq!(found["name"], "fail_notice");

    dead_res
        .run_action(
            &alice,
            "replay",
            &ActionTarget::Record(first_id.clone()),
            &Value::Null,
        )
        .await
        .unwrap();
    dead_res
        .run_action(
            &alice,
            "purge",
            &ActionTarget::Record(second_id.clone()),
            &Value::Null,
        )
        .await
        .unwrap();
    assert!(
        store
            .dead_letters(Some("sms"), None, 10)
            .await
            .unwrap()
            .is_empty()
    );

    let fcm_dead = dead_res
        .list(
            &alice,
            &TableQuery::new().with_filter("channel", json!("fcm")),
        )
        .await
        .unwrap();
    assert_eq!(fcm_dead.records().len(), 1);
    channels_res
        .run_action(
            &alice,
            "replay_channel",
            &ActionTarget::Record("fcm".to_owned()),
            &Value::Null,
        )
        .await
        .unwrap();
    assert!(
        store
            .dead_letters(Some("fcm"), None, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[test]
fn notify_ops_resources_have_localized_labels_and_icons() {
    let zh = Language::new(Locale::parse("zh-CN").unwrap(), None);
    let en = Language::new(Locale::en(), None);
    assert_eq!(NotifyChannelsResource::localized_label(&zh), "通知通道");
    assert_eq!(
        NotifyChannelsResource::localized_label(&en),
        "Notification channel"
    );
    assert_eq!(NotifyDeadLettersResource::localized_label(&zh), "通知死信");
    assert_eq!(
        NotifyDeadLettersResource::localized_label(&en),
        "Notification dead letter"
    );
    assert!(NotifyChannelsResource::icon().is_some());
    assert!(NotifyDeadLettersResource::icon().is_some());
}
