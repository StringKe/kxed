//! 回归测试：单回合内跨 spawn 携带认证/身份/闭包缓存、导航批量鉴权 SQL 去重、
//! 同回合写操作立即失效（成员移出与会话吊销零脏读），以及相邻回合与无作用域调用严格隔离。

use crate::auth::{
    AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore, RevokeScope,
};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, CredentialStatus, CredentialType, IdentityStatus, IdentityType,
    MembershipRecord, SessionKind, SessionWithUser, TenantInvitationRecord, TenantRecord, User,
    UserCredential, UserIdentity, UserMergeRecord, UserSession, UserStatus,
};
use crate::identity::store::{
    IdentityStore, MemoryIdentityStore, PageResult, SharedIdentityStore, TenancyStore,
    TenantSortBy, UserSortBy,
};
use crate::identity::{IdentityConfig, IdentityHandle, IdentityService, TenancyService};
use crate::livecell::{
    FlyAccountPlugin, FlyAccounts, FlyIdentityService, LivecellPlugin, carry_turn_auth_caches,
    with_turn_auth_caches,
};
use crate::session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use kxed_core::auth::BoxFuture;
use kxed_core::crypto::AppKeyRing;
use kxed_core::testing::PluginHarness;
use kxed_livecell::Viewer;
use kxed_livecell::fly::PanelAccess;
use kxed_livecell::fly::account::{AccountAdmin, NewAccount, Tenancy};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

mod store;
mod tenancy;

use self::store::setup_fly_harness;

#[derive(Default)]
pub(super) struct QueryCounts {
    pub(super) find_user_by_id: AtomicUsize,
    pub(super) list_identities_by_user: AtomicUsize,
    pub(super) list_credentials_by_user: AtomicUsize,
    pub(super) find_tenant: AtomicUsize,
    pub(super) find_active_membership: AtomicUsize,
}

impl QueryCounts {
    fn reset(&self) {
        self.find_user_by_id.store(0, Ordering::SeqCst);
        self.list_identities_by_user.store(0, Ordering::SeqCst);
        self.list_credentials_by_user.store(0, Ordering::SeqCst);
        self.find_tenant.store(0, Ordering::SeqCst);
        self.find_active_membership.store(0, Ordering::SeqCst);
    }
}

pub(super) struct CountingIdentityStore {
    pub(super) inner: MemoryIdentityStore,
    pub(super) counts: Arc<QueryCounts>,
}

impl CountingIdentityStore {
    fn pair() -> (SharedIdentityStore, Arc<QueryCounts>) {
        let counts = Arc::new(QueryCounts::default());
        let store: SharedIdentityStore = Arc::new(Self {
            inner: MemoryIdentityStore::new(),
            counts: Arc::clone(&counts),
        });
        (store, counts)
    }
}

#[tokio::test]
async fn allows_paths_and_profile_deduplicate_identity_queries_within_turn() {
    let mut h = setup_fly_harness().await;
    let paths: Vec<String> = (0..12).map(|i| format!("/t/acme/nav-{i}")).collect();

    h.counts.reset();
    with_turn_auth_caches(async {
        let decisions = h
            .accounts
            .allows_paths("admin", &h.viewer, &paths)
            .await
            .unwrap();
        assert_eq!(decisions, vec![true; 12]);

        let profile = h.accounts.profile(&h.viewer).await.unwrap();
        assert_eq!(profile.display_name.as_deref(), Some("Alice"));
        assert_eq!(profile.roles, vec!["admin".to_owned()]);

        assert!(
            h.accounts
                .allows("admin", &h.viewer, "/t/acme/orders")
                .await
                .unwrap()
        );
    })
    .await;

    assert_eq!(
        h.counts.find_user_by_id.load(Ordering::SeqCst),
        1,
        "user lookup must be deduplicated across allows_paths, compliance, profile, and allows"
    );
    assert_eq!(
        h.counts.find_tenant.load(Ordering::SeqCst),
        1,
        "tenant lookup must be deduplicated across all 12 nav paths"
    );
    assert_eq!(
        h.counts.find_active_membership.load(Ordering::SeqCst),
        1,
        "role/membership lookup must be deduplicated across all 12 nav paths and profile"
    );
    assert_eq!(
        h.counts.list_identities_by_user.load(Ordering::SeqCst),
        1,
        "account_summary identities must be shared between compliance and profile"
    );
    assert_eq!(
        h.counts.list_credentials_by_user.load(Ordering::SeqCst),
        1,
        "account_summary credentials must be shared between compliance and profile"
    );

    h.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn carry_turn_auth_caches_deduplicates_across_spawned_task_and_isolates_turns() {
    let mut h = setup_fly_harness().await;
    let paths: Vec<String> = (0..6).map(|i| format!("/t/acme/page-{i}")).collect();

    // Turn 1: pre-warm on parent task, then run checks on a spawned Tokio task via carry_turn_auth_caches.
    h.counts.reset();
    with_turn_auth_caches(async {
        assert!(
            h.accounts
                .allows("admin", &h.viewer, "/t/acme/work")
                .await
                .unwrap()
        );
        assert_eq!(h.counts.find_user_by_id.load(Ordering::SeqCst), 1);
        assert_eq!(h.counts.find_tenant.load(Ordering::SeqCst), 1);
        assert_eq!(h.counts.find_active_membership.load(Ordering::SeqCst), 1);

        let accounts = h.accounts.clone();
        let viewer = h.viewer.clone();
        let paths_cloned = paths.clone();
        let spawned = tokio::spawn(carry_turn_auth_caches(async move {
            let decisions = accounts
                .allows_paths("admin", &viewer, &paths_cloned)
                .await
                .unwrap();
            assert_eq!(decisions, vec![true; 6]);
            let profile = accounts.profile(&viewer).await.unwrap();
            assert_eq!(profile.display_name.as_deref(), Some("Alice"));
        }));
        spawned.await.unwrap();
    })
    .await;

    assert_eq!(
        h.counts.find_user_by_id.load(Ordering::SeqCst),
        1,
        "spawned task with carried turn cache must not re-query user"
    );
    assert_eq!(
        h.counts.find_tenant.load(Ordering::SeqCst),
        1,
        "spawned task with carried turn cache must not re-query tenant"
    );
    assert_eq!(
        h.counts.find_active_membership.load(Ordering::SeqCst),
        1,
        "spawned task with carried turn cache must not re-query membership"
    );

    // Turn 2: separate turn MUST NOT share Turn 1's cache.
    h.counts.reset();
    with_turn_auth_caches(async {
        assert!(
            h.accounts
                .allows("admin", &h.viewer, "/t/acme/work")
                .await
                .unwrap()
        );
    })
    .await;
    assert_eq!(
        h.counts.find_user_by_id.load(Ordering::SeqCst),
        1,
        "separate turn must start with a fresh cache"
    );

    // Outside any turn scope (e.g. WS periodic revalidation): no turn cache is used.
    h.counts.reset();
    assert!(
        h.accounts
            .allows("admin", &h.viewer, "/t/acme/work")
            .await
            .unwrap()
    );
    let after_first = h.counts.find_user_by_id.load(Ordering::SeqCst);
    assert!(after_first >= 1);
    assert!(
        h.accounts
            .allows("admin", &h.viewer, "/t/acme/work")
            .await
            .unwrap()
    );
    assert!(
        h.counts.find_user_by_id.load(Ordering::SeqCst) > after_first,
        "calls outside a turn scope must hit the live store without turn caching"
    );

    h.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn intra_turn_write_invalidation_exposes_revoked_membership_and_session_immediately() {
    let mut h = setup_fly_harness().await;

    // 1. Revoking tenant membership inside a spawned task within the same turn invalidates the turn cache.
    with_turn_auth_caches(async {
        assert!(
            h.accounts
                .allows("admin", &h.viewer, "/t/acme/work")
                .await
                .unwrap()
        );

        let accounts = h.accounts.clone();
        let user_id = h.user_id;
        tokio::spawn(carry_turn_auth_caches(async move {
            accounts
                .admin()
                .unwrap()
                .remove_member_in_tenant(user_id, "acme")
                .await
                .unwrap();
        }))
        .await
        .unwrap();

        assert!(
            !h.accounts
                .allows("admin", &h.viewer, "/t/acme/work")
                .await
                .unwrap(),
            "membership removal in the same turn must invalidate turn caches immediately"
        );
    })
    .await;

    // Re-add membership so we can test session revocation within a single turn.
    h.accounts
        .admin()
        .unwrap()
        .add_member_in_tenant(h.user_id, "acme", "admin")
        .await
        .unwrap();

    // 2. Revoking auth session inside a turn invalidates both request_cache and viewer_identity immediately.
    with_turn_auth_caches(async {
        assert!(
            h.accounts
                .allows("admin", &h.viewer, "/t/acme/work")
                .await
                .unwrap()
        );

        h.auth
            .revoke(
                &h.user_id.to_string(),
                RevokeScope::Session(h.session_id.clone()),
            )
            .await
            .unwrap();

        assert!(
            !h.accounts
                .allows("admin", &h.viewer, "/t/acme/work")
                .await
                .unwrap(),
            "session revocation in the same turn must invalidate turn caches immediately"
        );
    })
    .await;

    h.running.shutdown().await.unwrap();
}
