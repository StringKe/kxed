//! 由 `kxed` facade 重新导出的官方集成。每个 module 显式列出再导出的名字，plugin crate 新增的公开项要在这里登记后才进入 facade。

#[cfg(feature = "auth")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth")))]
pub mod auth {
    pub use kxed_plugin_auth::{
        argon2, hash_recovery_code, install_crypto_provider, jsonwebtoken, login_url,
        matches_recovery_code, recovery_codes, return_path, AnonymousPaths, AnonymousRule,
        AppCtxAuth, AuthAudit, AuthCapability, AuthConfig, AuthError, AuthGuard, AuthGuardConfig,
        AuthGuards, AuthKind, AuthMetrics, AuthOutcome, AuthPlugin, AuthPolicy, AuthPrincipal,
        AuthSessionInfo, AuthSessionValidator, AuthSessions, AuthStore, AuthStoreOrigin,
        GuardPathConfig, IdentityClaimConfig, IssuedToken, JwtAlgorithm, JwtConfig, JwtKeyConfig,
        JwtKeyMaterial, LoginOptions, LoginPageRegistration, LoginPolicy, LoginStep,
        MemoryAuthStore, PasswordConfig, PasswordVerifier, PasswordVerifyError, PendingLogin,
        RevokeScope, SharedAuthStore, StatefulAuthConfig, StoredAuthSession, StoredTotp,
        TokenScope, TotpError, TotpSecret, TwoFactorAccounts, TwoFactorLogin, UnavailableCause,
        LOGIN_CHALLENGE_LIFETIME, TOTP_STEP_SECONDS, TWO_FACTOR_QUOTA,
    };
    pub use kxed_plugin_auth::{
        require_recent_auth, AuthEvent, AuthObserver, PasswordCheck, RecentAuth, RequireRecentAuth,
        RequireRecentAuthService, TotpAccounts, TotpEnrollment, TotpSetup,
        PASSWORD_CONFIRMATION_QUOTA, RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME,
        RECENT_AUTH_SESSION_KEY, RECOVERY_CODE_COUNT, TOTP_SETUP_LIFETIME,
    };
    #[cfg(any(
        feature = "auth-sqlite",
        feature = "auth-postgres",
        feature = "auth-mysql",
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    ))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "auth-sqlite",
            feature = "auth-postgres",
            feature = "auth-mysql",
            feature = "seaorm-sqlite",
            feature = "seaorm-postgres",
            feature = "seaorm-mysql"
        )))
    )]
    pub use kxed_plugin_auth::{
        sea_orm, user_recovery_codes, users, SeaOrmAccounts, SqlAuthStore, TotpRekey,
        ACCOUNT_LOGIN_QUOTA, LOGIN_QUOTA, MIN_PASSWORD_CHARS, SOURCE_QUOTA,
    };
}

#[cfg(feature = "authz")]
#[cfg_attr(docsrs, doc(cfg(feature = "authz")))]
pub mod authz {
    pub use kxed_plugin_authz::{
        AppCtxAuthorization, AuthorizationCapability, AuthorizationConfig, AuthorizationError,
        AuthorizationMetrics, AuthorizationOutcome, AuthorizationPlugin, AuthorizationService,
        GroupingRule, ObjectMatch, PolicyAction, PolicyEffect, PolicyPrincipal, PolicyRule,
    };
}

#[cfg(feature = "cache")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache")))]
pub mod cache {
    pub use kxed_plugin_cache::{
        AppCtxCache, Cache, CacheBackendKind, CacheCapability, CacheConfig, CacheError, CacheKey,
        CacheLocality, CacheLock, CachePlugin, CacheRedisConfig, CacheScope, CacheUsage,
        CacheValue, MAX_KEY_BYTES, MAX_TTL, WEBHOOK_PROCESSING_TTL,
    };
}

#[cfg(feature = "features")]
#[cfg_attr(docsrs, doc(cfg(feature = "features")))]
pub mod features {
    pub use kxed_plugin_features::{
        require_feature, AppCtxFeatures, FeatureRollout, Features, FeaturesConfig, FeaturesError,
        FeaturesPlugin, RequireFeature, RequireFeatureService, FEATURES_TABLE,
        MAX_FEATURE_NAME_BYTES, MAX_OVERRIDES, MAX_SCOPE_BYTES,
    };
}

#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub mod http_client {
    pub use kxed_plugin_http_client::{
        AppCtxHttp, HttpClient, HttpClientCapability, HttpClientConfig, HttpClientError,
        HttpClientPlugin, HttpRequest, HttpResponse, Method, MAX_RESPONSE_BYTES,
    };
    #[cfg(feature = "testing")]
    #[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
    pub use kxed_plugin_http_client::{FakeResponse, HttpFake, RecordedRequest};
}

#[cfg(feature = "i18n")]
#[cfg_attr(docsrs, doc(cfg(feature = "i18n")))]
pub mod i18n {
    pub use kxed_plugin_i18n::{
        check_setup, cookie_locale, load_dir, locale_set_cookie, negotiate, render_metrics,
        AppCtxI18n, Catalog, CatalogBuilder, DateLength, I18n, I18nCapability, I18nConfig,
        I18nError, I18nPlugin, Language, LanguageSetup, Locale, LocaleCookie, LocaleInputs,
        MessageArg, PageLanguage, RequestLanguage, LOCALE_COOKIE, LOCALE_COOKIE_MAX_AGE,
        MAX_ACCEPT_LANGUAGE_BYTES, MAX_LOCALE_BYTES,
    };
}

#[cfg(feature = "inspect")]
#[cfg_attr(docsrs, doc(cfg(feature = "inspect")))]
pub mod inspect {
    pub use kxed_plugin_inspect::{
        layer, InspectConfig, InspectPlugin, InspectedLog, InspectedRequest, InspectedRequests,
        InspectedStatement, MAX_ENTRIES,
    };
}

#[cfg(feature = "livecell")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell")))]
pub mod livecell {
    /// `kxed-livecell-fly` 整体再导出；Resource service 用的 host 侧错误映射也放在这里，与 `ResourceError` 同一处导入。
    #[cfg(feature = "livecell-fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly")))]
    pub mod fly {
        pub use kxed_livecell_fly::*;
        pub use kxed_plugin_livecell::into_resource_error;
    }
    #[cfg(feature = "livecell-sdui")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-sdui")))]
    pub use kxed_plugin_livecell::sdui;
    pub use kxed_plugin_livecell::{
        elements, html, idle_metrics, into_live_error, mesh, negotiate, runtime_error_of,
        runtime_metrics, script, store, style, AddressError, AppCtxLivecell, AssetConfig,
        AssetDescriptor, AssetDescriptorSource, AssetDirError, AssetOverrideReport,
        AssetPublishReport, AssetSource, Assets, AuthorizeReason, Catalog, ClientKind,
        ClientMessage, CommandError, ComponentBox, ComponentCall, ComponentEvent, ComponentFuture,
        ComponentOperation, ComponentUpdate, ConnectOutcome, ConnectedPage, Dispatch, Document,
        DocumentError, Effect, EventCtx, ForwardConfig, HeadTag, Html, I18nError, InboxFuture,
        Language, Layout, LiveComponent, LiveError, LiveErrorKind, LiveNotice, LiveResult,
        LiveResultExt, LiveTest, Livecell, LivecellAppCtx, LivecellConfig, LivecellCookieConfig,
        LivecellForward, LivecellInbound, LivecellLimits, LivecellMetricsSnapshot, LivecellPlugin,
        LivecellRuntime, LivecellSwitchMode, LocalAddressing, Locale, LocaleInputs, MessageArg,
        MountCtx, MountError, MountReason, MountedPage, NoticeCopy, NotificationRecord,
        NotificationRenderer, PageAddressing, PageCallError, PageChrome, PageLanguage, QueryCtx,
        RecoveryConfig, RenderCtx, RenderOperation, RequestLanguage, RequestViewer, RuntimeError,
        Script, ScriptOrder, ServerMessage, Slot, StreamAt, Style, Text, TopicAuthorizer,
        TopicMessage, UploadCredentials, UploadHandler, UploadLocality, UploadRequest,
        UploadTokenKey, UploadedFile, Viewer, ViewerProfile, ViewerTenant, ALPINE_VERSION,
        ASSET_VERSION, FIELD_ADD, FIELD_APPEND, FIELD_DATE, FIELD_DUPLICATE, FIELD_LOAD_MORE,
        FIELD_NEXT, FIELD_PREV, FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT, FIELD_TOGGLE,
        LOCALE_COOKIE, MAX_TOPIC_MESSAGE_BYTES, PROTOCOL_VERSION, REQUIRED_CSP, STYLE_CSS,
        THEME_ATTRIBUTE, THEME_STORAGE_KEY,
    };
    #[cfg(feature = "livecell-fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly")))]
    pub use kxed_plugin_livecell::{
        FlyAccountConfig, FlyAccountPlugin, FlyAccountResourceError, FlyAccounts, FlyActor,
        FlyAdmin, FlyRecordAudit, USERNAME_TAKEN_CODE,
    };
    #[cfg(feature = "livecell-fly-seaorm")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly-seaorm")))]
    pub use kxed_plugin_livecell::{FlyDatabaseAccountPlugin, FlyPanels, FlyTwoFactor};
    #[cfg(feature = "livecell-object-store")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-object-store")))]
    pub use kxed_plugin_livecell::{ObjectStoreUploadConfig, ObjectStoreUploads};
}

#[cfg(feature = "notify")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify")))]
pub mod notify {
    #[cfg(feature = "http-client")]
    #[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
    pub use kxed_plugin_notify::HttpChannel;
    pub use kxed_plugin_notify::{
        AppCtxNotify, ChannelDelivery, ChannelStatus, Channels, DatabaseNotification, DeadLetter,
        DeadLetterReplay, Notification, Notifications, Notify, NotifyCapability, NotifyChannel,
        NotifyConfig, NotifyError, NotifyPlugin, NotifyRelay, NotifyStore, Recipient,
        RecipientUpdate, RelayReport, Sent, DEAD_LETTER_TABLE, MAX_BATCH_SIZE, MAX_BODY_BYTES,
        MAX_COUNTED_PENDING_ROWS, MAX_NAME_BYTES, MAX_PURGE_IDS, MAX_RECIPIENT_ID_BYTES,
        MAX_RECIPIENT_KIND_BYTES, MAX_REPLAY_ROWS, NOTIFICATIONS_TABLE, OUTBOX_TABLE,
    };
}

#[cfg(feature = "object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
pub mod object_store {
    pub use kxed_plugin_object_store::{
        object_store, AppCtxObjectStore, LocalStoreConfig, ObjectPage, ObjectPath, ObjectReader,
        ObjectStoreCapability, ObjectStoreClient, ObjectStoreConfig, ObjectStoreError,
        ObjectStorePlugin, ObjectWriter, S3Config, MAX_LIST_PAGE,
    };
    #[cfg(feature = "multipart")]
    #[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
    pub use kxed_plugin_object_store::{FilePartStore, StoredFile};
}

#[cfg(feature = "openapi")]
#[cfg_attr(docsrs, doc(cfg(feature = "openapi")))]
pub mod openapi {
    pub use kxed_plugin_openapi::{routes, utoipa, OpenApiConfig, OpenApiPlugin, Routes};
}

#[cfg(feature = "redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis")))]
pub mod redis {
    #[cfg(feature = "redis-replicas")]
    #[cfg_attr(docsrs, doc(cfg(feature = "redis-replicas")))]
    pub use kxed_plugin_redis::RedisReplicaConfig;
    pub use kxed_plugin_redis::{
        fred, redis_error_of, AppCtxRedis, RedisCapability, RedisConfig, RedisError, RedisPlugin,
        RedisPool,
    };
}

#[cfg(feature = "search")]
#[cfg_attr(docsrs, doc(cfg(feature = "search")))]
pub mod search {
    #[cfg(feature = "search-elasticsearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-elasticsearch")))]
    pub use kxed_plugin_search::ElasticsearchEngine;
    #[cfg(feature = "search-opensearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-opensearch")))]
    pub use kxed_plugin_search::OpenSearchEngine;
    pub use kxed_plugin_search::{
        hydrate, scope_condition, sync, AnalyticsConfig, AnalyticsEngine, AnalyticsOrder,
        AnalyticsQuery, AnalyticsRows, AppCtxSearch, ColumnMeta, ColumnRole, Comparison,
        ConfiguredSearchEngine, DatabaseEngine, Dimension, Engine, EngineCapabilities, FieldType,
        Filter, FilterValue, Having, Hydrated, IndexOperation, IndexSchema, IndexWriter, Interval,
        MemoryEngine, Metric, OperationOutcome, RawQuery, Scope, Search, SearchCapability,
        SearchConfig, SearchEngine, SearchEngineKind, SearchError, SearchHits, SearchLimits,
        SearchPage, SearchPlugin, SearchRequest, Searchable, Sort, SortOrder, Total,
        DEFAULT_ANALYTICS_ROWS, DEFAULT_LIMIT, DEFAULT_TEXT_SEARCH_CONFIG, MAX_ANALYTICS_ROWS,
        MAX_IN_VALUES, MAX_LIMIT, MAX_TEXT_BYTES, MAX_WINDOW,
    };
    #[cfg(feature = "search-clickhouse")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-clickhouse")))]
    pub use kxed_plugin_search::{ClickHouseConfig, ClickHouseEngine, ClickHouseOptions};
    #[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "search-elasticsearch", feature = "search-opensearch")))
    )]
    pub use kxed_plugin_search::{
        ClusterAuth, ClusterConfig, ElasticsearchOptions, OpenSearchOptions, Refresh,
        RefreshSetting,
    };
    #[cfg(feature = "search-lake")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-lake")))]
    pub use kxed_plugin_search::{
        LakeConfig, LakeEngine, LakeTable, TextMatch, TextMatchSetting, DEFAULT_LAKE_QUERY_TIMEOUT,
        MAX_LAKE_QUERY_TIMEOUT,
    };
    #[cfg(feature = "search-meilisearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-meilisearch")))]
    pub use kxed_plugin_search::{MeilisearchConfig, MeilisearchEngine};
    #[cfg(feature = "search-typesense")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-typesense")))]
    pub use kxed_plugin_search::{TypesenseConfig, TypesenseEngine};
}

#[cfg(feature = "security")]
#[cfg_attr(docsrs, doc(cfg(feature = "security")))]
pub mod security {
    pub use kxed_plugin_security::{
        AppCtxRateLimiter, CorsConfig, CsrfConfig, HttpsRedirectConfig, RateLimitBackendKind,
        RateLimitConfig, RateLimitError, RateLimiter, RateQuota, RateQuotaError, RateStatus,
        RouteRateLimitConfig, SecurityCapability, SecurityConfig, SecurityHeadersConfig,
        SecurityMetrics, SecurityPlugin, SecurityRejectReason, TrustedProxyConfig,
        TrustedProxyPolicy,
    };
}

#[cfg(feature = "session")]
#[cfg_attr(docsrs, doc(cfg(feature = "session")))]
pub mod session {
    #[cfg(feature = "session-redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "session-redis")))]
    pub use kxed_plugin_session::RedisSessionStore;
    #[cfg(any(
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    ))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "seaorm-sqlite",
            feature = "seaorm-postgres",
            feature = "seaorm-mysql"
        )))
    )]
    pub use kxed_plugin_session::SqlSessionStore;
    pub use kxed_plugin_session::{
        clear_authenticated, csrf_token, cycle_id_keep_old, is_authenticated, mark_authenticated,
        persist_until, session_block, tower_sessions, verify_csrf, AppCtxSession, CookieProtection,
        CsrfError, CsrfToken, Expiry, FlashedInput, LoadedRecord, MemorySessionStore,
        ParseSessionKeyError, RequireCsrfHeader, SameSiteConfig, Session, SessionAnonymousConfig,
        SessionBackend, SessionBackendKind, SessionBackendOperation, SessionBlock,
        SessionBlockService, SessionCapability, SessionClass, SessionConfig, SessionCookieConfig,
        SessionError, SessionExpiry, SessionKey, SessionMemoryConfig, SessionMetrics,
        SessionPlugin, SessionReader, SessionRecords, SessionStore, SessionStoreLocality,
        SessionStoreScope, StoredRecord, AUTHENTICATED_KEY, CSRF_HEADER, CSRF_SESSION_KEY,
        PERSIST_UNTIL_KEY,
    };
}

#[cfg(feature = "templates")]
#[cfg_attr(docsrs, doc(cfg(feature = "templates")))]
pub mod templates {
    pub use kxed_plugin_templates::{
        minijinja, AppCtxTemplates, Rendered, Templates, TemplatesCapability, TemplatesConfig,
        TemplatesPlugin,
    };
}

#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "seaorm-postgres",
        feature = "seaorm-mysql",
        feature = "seaorm-sqlite"
    )))
)]
pub mod seaorm {
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub use kxed_plugin_seaorm::sea_orm_migration;
    /// SeaORM 的 `MigrationTrait` 与 `MigratorTrait` 用 `async_trait` 声明，实现它们时写 `#[async_trait]`。
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
    /// 测试用的 `Factory` 与 `TestDatabase`。
    #[cfg(feature = "testing")]
    #[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
    pub use kxed_plugin_seaorm::testing;
    pub use kxed_plugin_seaorm::{
        audit, bound_release, close_budget, dialect, fence, lock_version, sea_orm, tenant,
        transaction, AppCtxDatabase, AsConnection, DatabaseCapability, DatabaseConfig,
        DatabaseConnection, ErrorCause, Found, FoundWithTrashed, NamedConnections, PaginateJson,
        RouteBinding, SeaOrmPlugin, Seed, Seeder, Seeders, SlowStatementLevel, SqlDialect,
        SqliteJournalMode, DATABASE_CONNECTION_MISSING,
    };
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub use kxed_plugin_seaorm::{
        down_serialized, migrate_serialized, MigrationLock, MigrationState, RollbackError,
        SeaOrmMigrations, SerializedMigration,
    };
}
