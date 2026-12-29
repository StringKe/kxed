use super::*;

impl IdentityStore for CountingIdentityStore {
    fn ping(&self) -> BoxFuture<'_, Result<(), IdentityError>> {
        self.inner.ping()
    }

    fn insert_user<'a>(&'a self, user: User) -> BoxFuture<'a, Result<User, IdentityError>> {
        self.inner.insert_user(user)
    }

    fn find_user_by_id(&self, user_id: i64) -> BoxFuture<'_, Result<Option<User>, IdentityError>> {
        self.counts.find_user_by_id.fetch_add(1, Ordering::SeqCst);
        self.inner.find_user_by_id(user_id)
    }

    fn find_user_by_public_id<'a>(
        &'a self,
        realm_id: &'a str,
        public_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<User>, IdentityError>> {
        self.inner.find_user_by_public_id(realm_id, public_id)
    }

    fn update_user<'a>(&'a self, user: User) -> BoxFuture<'a, Result<User, IdentityError>> {
        self.inner.update_user(user)
    }

    fn list_users<'a>(
        &'a self,
        realm_id: Option<&'a str>,
        identifier_prefix: Option<&'a str>,
        sort: UserSortBy,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<User>, IdentityError>> {
        self.inner
            .list_users(realm_id, identifier_prefix, sort, offset, limit)
    }

    fn count_users_by_status<'a>(
        &'a self,
        realm_id: &'a str,
        status: UserStatus,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.count_users_by_status(realm_id, status)
    }

    fn revoke_realm_all_before<'a>(
        &'a self,
        realm_id: &'a str,
        before: UtcTimestamp,
        reason: &'a str,
        actor: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner
            .revoke_realm_all_before(realm_id, before, reason, actor)
    }

    fn purge_expired_guests<'a>(
        &'a self,
        realm_id: &'a str,
        created_before: UtcTimestamp,
        batch_size: u64,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner
            .purge_expired_guests(realm_id, created_before, batch_size)
    }

    fn insert_identity<'a>(
        &'a self,
        identity: UserIdentity,
    ) -> BoxFuture<'a, Result<UserIdentity, IdentityError>> {
        self.inner.insert_identity(identity)
    }

    fn update_identity<'a>(
        &'a self,
        identity: UserIdentity,
    ) -> BoxFuture<'a, Result<UserIdentity, IdentityError>> {
        self.inner.update_identity(identity)
    }

    fn find_identity_by_key<'a>(
        &'a self,
        scope_key: &'a str,
        identity_type: &'a IdentityType,
        identifier_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<UserIdentity>, IdentityError>> {
        self.inner
            .find_identity_by_key(scope_key, identity_type, identifier_key)
    }

    fn find_identities_by_erased_hashes<'a>(
        &'a self,
        scope_key: &'a str,
        identity_type: &'a IdentityType,
        candidate_hashes: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<UserIdentity>, IdentityError>> {
        self.inner
            .find_identities_by_erased_hashes(scope_key, identity_type, candidate_hashes)
    }

    fn list_identities_by_user<'a>(
        &'a self,
        user_id: i64,
        status: Option<IdentityStatus>,
    ) -> BoxFuture<'a, Result<Vec<UserIdentity>, IdentityError>> {
        self.counts
            .list_identities_by_user
            .fetch_add(1, Ordering::SeqCst);
        self.inner.list_identities_by_user(user_id, status)
    }

    fn insert_credential<'a>(
        &'a self,
        credential: UserCredential,
    ) -> BoxFuture<'a, Result<UserCredential, IdentityError>> {
        self.inner.insert_credential(credential)
    }

    fn update_credential<'a>(
        &'a self,
        credential: UserCredential,
    ) -> BoxFuture<'a, Result<UserCredential, IdentityError>> {
        self.inner.update_credential(credential)
    }

    fn find_credential_by_id(
        &self,
        credential_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserCredential>, IdentityError>> {
        self.inner.find_credential_by_id(credential_id)
    }

    fn find_credential_by_lookup<'a>(
        &'a self,
        credential_type: CredentialType,
        lookup_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<UserCredential>, IdentityError>> {
        self.inner
            .find_credential_by_lookup(credential_type, lookup_hash)
    }

    fn list_credentials_by_user<'a>(
        &'a self,
        user_id: i64,
        credential_type: Option<CredentialType>,
        status: Option<CredentialStatus>,
    ) -> BoxFuture<'a, Result<Vec<UserCredential>, IdentityError>> {
        self.counts
            .list_credentials_by_user
            .fetch_add(1, Ordering::SeqCst);
        self.inner
            .list_credentials_by_user(user_id, credential_type, status)
    }

    fn force_rotate_passwords_in_realm<'a>(
        &'a self,
        realm_id: &'a str,
        actor: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.force_rotate_passwords_in_realm(realm_id, actor)
    }

    fn list_active_encrypted_credentials<'a>(
        &'a self,
        after_id: i64,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<UserCredential>, IdentityError>> {
        self.inner
            .list_active_encrypted_credentials(after_id, limit)
    }

    fn insert_session<'a>(
        &'a self,
        session: UserSession,
    ) -> BoxFuture<'a, Result<UserSession, IdentityError>> {
        self.inner.insert_session(session)
    }

    fn find_session_with_user_by_token_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<SessionWithUser>, IdentityError>> {
        self.inner.find_session_with_user_by_token_hash(token_hash)
    }

    fn find_session_by_id(
        &self,
        session_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserSession>, IdentityError>> {
        self.inner.find_session_by_id(session_id)
    }

    fn list_active_sessions_by_user(
        &self,
        user_id: i64,
        now: UtcTimestamp,
    ) -> BoxFuture<'_, Result<Vec<UserSession>, IdentityError>> {
        self.inner.list_active_sessions_by_user(user_id, now)
    }

    fn touch_and_renew_session<'a>(
        &'a self,
        session_id: i64,
        new_expires_at: UtcTimestamp,
        last_seen_at: UtcTimestamp,
        last_seen_ip: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner
            .touch_and_renew_session(session_id, new_expires_at, last_seen_at, last_seen_ip)
    }

    fn revoke_session<'a>(
        &'a self,
        session_id: i64,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.revoke_session(session_id, reason, now)
    }

    fn revoke_user_sessions<'a>(
        &'a self,
        user_id: i64,
        session_kind: Option<SessionKind>,
        except_session_id: Option<i64>,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner
            .revoke_user_sessions(user_id, session_kind, except_session_id, reason, now)
    }

    fn revoke_tenant_sessions<'a>(
        &'a self,
        tenant_id: &'a str,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.revoke_tenant_sessions(tenant_id, reason, now)
    }

    fn switch_session_tenant<'a>(
        &'a self,
        session_id: i64,
        new_tenant_id: &'a str,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.switch_session_tenant(session_id, new_tenant_id)
    }

    fn purge_expired_sessions<'a>(
        &'a self,
        expired_before: UtcTimestamp,
        revoked_before: UtcTimestamp,
        batch_size: u64,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner
            .purge_expired_sessions(expired_before, revoked_before, batch_size)
    }

    fn append_auth_event<'a>(
        &'a self,
        event: AuthEventRecord,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        self.inner.append_auth_event(event)
    }

    fn list_auth_events_by_user(
        &self,
        user_id: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<AuthEventRecord>, IdentityError>> {
        self.inner.list_auth_events_by_user(user_id, limit)
    }

    fn insert_user_merge<'a>(
        &'a self,
        merge: UserMergeRecord,
    ) -> BoxFuture<'a, Result<UserMergeRecord, IdentityError>> {
        self.inner.insert_user_merge(merge)
    }

    fn find_merge_by_from_user(
        &self,
        from_user_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserMergeRecord>, IdentityError>> {
        self.inner.find_merge_by_from_user(from_user_id)
    }
}

pub(super) struct Harness {
    pub(super) running: kxed_core::testing::RunningPluginHarness,
    pub(super) accounts: Arc<FlyAccounts>,
    pub(super) auth: Arc<AuthSessions>,
    pub(super) counts: Arc<QueryCounts>,
    pub(super) user_id: i64,
    pub(super) viewer: Viewer,
    pub(super) session_id: String,
}

pub(super) async fn setup_fly_harness() -> Harness {
    let (store, counts) = CountingIdentityStore::pair();
    let raw_key: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(29).wrapping_add(13));
    let keyring = AppKeyRing::new(
        kxed_core::crypto::AppKey::from_bytes(&raw_key).unwrap(),
        Vec::new(),
    );
    let identity_service = IdentityService::new(store, IdentityConfig::default(), keyring).unwrap();
    let handle = IdentityHandle::new(identity_service);
    let tenancy = TenancyService::new(handle.clone());
    let fly_service = FlyIdentityService::new(handle, "default", Some(tenancy));

    let owner_id = fly_service
        .create_user(NewAccount {
            username: "owner",
            display_name: "Owner",
            password: "correct-password-123",
        })
        .await
        .unwrap();
    let user_id = fly_service
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: "correct-password-123",
        })
        .await
        .unwrap();
    fly_service
        .provision_tenant("acme", "Acme Corp", owner_id, "owner")
        .await
        .unwrap();
    fly_service
        .add_member_in_tenant(user_id, "acme", "admin")
        .await
        .unwrap();
    let stamp = fly_service
        .find_security_stamp(user_id)
        .await
        .unwrap()
        .expect("security stamp");

    let accounts = Arc::new(
        FlyAccounts::new("/account", "/t/{tenant}/work", fly_service)
            .unwrap()
            .with_tenancy(Tenancy::Multi),
    );
    let session_backend = MemorySessionStore::new(256, 256);
    let running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::backend(session_backend.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(256).unwrap()),
                    accounts.clone(),
                )
                .with_sessions(),
        )
        .plugin(LivecellPlugin::new())
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();

    let auth = running.require_state::<AuthSessions>().unwrap();
    let records = Arc::new(SessionRecords::new(session_backend));
    let session = Session::new(None, records, None);
    let info = auth
        .login(
            &session,
            AuthPrincipal::new(user_id.to_string())
                .with_tenant("acme")
                .with_security_stamp(stamp),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let viewer = Viewer::authenticated(user_id.to_string())
        .with_guard(auth.guard().as_str())
        .with_auth_session(info.id.as_str())
        .with_tenant("acme");

    Harness {
        running,
        accounts,
        auth,
        counts,
        user_id,
        viewer,
        session_id: info.id,
    }
}
