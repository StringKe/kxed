use crate::livecell::{FlyRecordAudit, LivecellPlugin, Viewer};
use kxed_core::audit::{Actor, ActorIdKind, within_actor};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::{AuditActorId, AuditStamp, RecordAudit, ResourceErrorKind};

const UUID: &str = "67e55044-10b1-426f-9247-bb680e5fe0c8";
const UUID_BYTES: [u8; 16] = [
    0x67, 0xe5, 0x50, 0x44, 0x10, 0xb1, 0x42, 0x6f, 0x92, 0x47, 0xbb, 0x68, 0x0e, 0x5f, 0xe0, 0xc8,
];

fn stamp(kind: ActorIdKind, viewer: &Viewer) -> Result<AuditStamp, ResourceErrorKind> {
    FlyRecordAudit::new(kind)
        .stamp(viewer)
        .map_err(|error| error.kind())
}

fn stamped(actor_type: &str, actor_id: AuditActorId) -> Result<AuditStamp, ResourceErrorKind> {
    Ok(AuditStamp {
        actor_type: actor_type.into(),
        actor_id,
    })
}

fn admin(subject: &str) -> Viewer {
    Viewer::authenticated(subject).with_guard("admin")
}

#[test]
fn guard_and_subject_convert_to_the_configured_actor_id() {
    assert_eq!(
        stamp(ActorIdKind::BigInt, &admin("42").with_tenant("acme")),
        stamped("admin", AuditActorId::Int(42))
    );
    assert_eq!(
        stamp(ActorIdKind::Uuid, &admin(UUID)),
        stamped("admin", AuditActorId::Uuid(UUID_BYTES))
    );
    assert_eq!(
        stamp(ActorIdKind::Varchar(8), &admin("alice")),
        stamped("admin", AuditActorId::Text("alice".into()))
    );
}

/// 模拟登录的页面写入记真实操作者，组件回调的 `current_actor()` 与 Fly 资源的审计列同一结论。
#[tokio::test]
async fn an_impersonated_viewer_is_recorded_as_the_operator() {
    let acting = admin("42").with_impersonator("7");
    assert_eq!(
        stamp(ActorIdKind::BigInt, &acting),
        stamped("admin", AuditActorId::Int(7))
    );
    let runtime = kxed_livecell::LivecellRuntime::default();
    let actor = crate::livecell::assembly::as_viewer(&runtime, &acting, async {
        kxed_core::audit::current_actor()
    });
    assert_eq!(actor.await, Actor::new("admin", "7").unwrap());
}

#[tokio::test]
async fn anonymous_viewers_use_the_current_actor() {
    let anonymous = Viewer::anonymous().with_guard("admin");
    assert_eq!(
        stamp(ActorIdKind::BigInt, &anonymous),
        stamped("system", AuditActorId::Int(0))
    );
    let janitor = within_actor(Actor::janitor(), async {
        stamp(ActorIdKind::Uuid, &Viewer::anonymous())
    })
    .await;
    assert_eq!(janitor, stamped("janitor", AuditActorId::Uuid([0; 16])));
    let user = within_actor(Actor::new("user", "7").unwrap(), async {
        stamp(ActorIdKind::Varchar(4), &anonymous)
    })
    .await;
    assert_eq!(user, stamped("user", AuditActorId::Text("7".into())));
    let viewer_wins = within_actor(Actor::new("user", "7").unwrap(), async {
        stamp(ActorIdKind::BigInt, &admin("42"))
    })
    .await;
    assert_eq!(viewer_wins, stamped("admin", AuditActorId::Int(42)));
}

#[tokio::test]
async fn unconvertible_viewers_fail_instead_of_recording_system() {
    assert_eq!(
        stamp(ActorIdKind::BigInt, &Viewer::authenticated("42")),
        Err(ResourceErrorKind::Failed)
    );
    for (subject, kind) in [
        ("alice", ActorIdKind::BigInt),
        ("007", ActorIdKind::BigInt),
        ("42", ActorIdKind::Uuid),
        ("67E55044-10B1-426F-9247-BB680E5FE0C8", ActorIdKind::Uuid),
        ("alice", ActorIdKind::Varchar(3)),
    ] {
        assert_eq!(stamp(kind, &admin(subject)), Err(ResourceErrorKind::Failed));
    }
    let scoped = within_actor(Actor::new("user", "alice").unwrap(), async {
        stamp(ActorIdKind::BigInt, &Viewer::anonymous())
    })
    .await;
    assert_eq!(scoped, Err(ResourceErrorKind::Failed));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn livecell_start_provides_record_audit_for_the_configured_actor_id_type() {
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "uuid")
        .plugin(LivecellPlugin::new())
        .boot()
        .await
        .unwrap();
    let audit = running.state::<FlyRecordAudit>().unwrap();
    assert_eq!(
        audit.stamp(&admin(UUID)).map_err(|error| error.kind()),
        stamped("admin", AuditActorId::Uuid(UUID_BYTES))
    );
    assert_eq!(
        audit.stamp(&admin("42")).map_err(|error| error.kind()),
        Err(ResourceErrorKind::Failed)
    );
    running.shutdown().await.unwrap();
}

#[test]
fn with_actor_type_and_resolver_override_guard_while_preserving_default() {
    let fixed = FlyRecordAudit::new(ActorIdKind::BigInt).with_actor_type("employee");
    assert_eq!(fixed.actor_type(), Some("employee"));
    assert_eq!(
        fixed
            .stamp(&Viewer::authenticated("42").with_guard("user"))
            .map_err(|e| e.kind()),
        stamped("employee", AuditActorId::Int(42))
    );
    assert_eq!(
        fixed
            .stamp(
                &Viewer::authenticated("42")
                    .with_guard("user")
                    .with_impersonator("9")
            )
            .map_err(|e| e.kind()),
        stamped("employee", AuditActorId::Int(9))
    );
    assert_eq!(
        fixed
            .actor(&Viewer::authenticated("42").with_guard("user"))
            .unwrap(),
        Actor::new("employee", "42").unwrap()
    );

    let dynamic = FlyRecordAudit::new(ActorIdKind::BigInt)
        .with_actor_type("employee")
        .with_actor_type_resolver(|viewer| {
            (viewer.guard() == Some("app")).then(|| std::sync::Arc::from("app"))
        });
    assert_eq!(
        dynamic
            .stamp(&Viewer::authenticated("10").with_guard("app"))
            .map_err(|e| e.kind()),
        stamped("app", AuditActorId::Int(10))
    );
    assert_eq!(
        dynamic
            .stamp(&Viewer::authenticated("10").with_guard("user"))
            .map_err(|e| e.kind()),
        stamped("employee", AuditActorId::Int(10))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn livecell_start_inherits_fly_accounts_audit_actor_type() {
    let accounts = std::sync::Arc::new(
        crate::livecell::FlyAccounts::new(
            "/account",
            "/admin",
            super::service::Directory::default(),
        )
        .unwrap()
        .with_audit_actor_type("employee"),
    );
    assert_eq!(accounts.audit_actor_type().as_deref(), Some("employee"));
    assert_eq!(
        accounts
            .record_audit(ActorIdKind::BigInt)
            .stamp(&Viewer::authenticated("12").with_guard("user"))
            .map_err(|e| e.kind()),
        stamped("employee", AuditActorId::Int(12))
    );
    let mut running = PluginHarness::new()
        .state(accounts.as_ref().clone())
        .plugin(LivecellPlugin::new())
        .boot()
        .await
        .unwrap();
    let audit = running.state::<FlyRecordAudit>().unwrap();
    assert_eq!(audit.actor_type(), Some("employee"));
    assert_eq!(
        audit
            .stamp(&Viewer::authenticated("12").with_guard("user"))
            .map_err(|e| e.kind()),
        stamped("employee", AuditActorId::Int(12))
    );
    running.shutdown().await.unwrap();
}
