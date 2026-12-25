use super::*;
use kxed_core::crypto::WebhookScheme;
use kxed_core::http::HeaderValue;
use kxed_core::http::header::HOST;

struct BotMapResolver {
    secrets: BTreeMap<String, InboundWebhookCredential>,
}

impl InboundWebhookSecretResolver for BotMapResolver {
    fn resolve<'a>(
        &'a self,
        ctx: &'a InboundWebhookCtx<'a>,
    ) -> BoxFuture<'a, Result<Option<InboundWebhookCredential>, InboundWebhookError>> {
        let cred = ctx
            .path_params
            .get("bot_id")
            .and_then(|id| self.secrets.get(id))
            .cloned();
        Box::pin(async move { Ok(cred) })
    }
}

#[tokio::test]
async fn secret_header_host_whitelist_and_memory_dedupe_work() {
    let mut map = BTreeMap::new();
    map.insert(
        "bot-7".to_owned(),
        InboundWebhookCredential::secret_header("x-telegram-bot-api-secret-token", "top-secret-42")
            .with_allowed_hosts(["hooks.example.com"]),
    );
    let verifier = InboundWebhookVerifier::new(Arc::new(BotMapResolver { secrets: map }))
        .with_dedupe_store(Arc::new(MemoryInboundDedupeStore::new()));

    let mut params = BTreeMap::new();
    params.insert("bot_id".to_owned(), "bot-7".to_owned());

    // Host 未在白名单时返回 HostNotAllowed -> 404。
    let mut bad_host = HeaderMap::new();
    bad_host.insert(HOST, HeaderValue::from_static("evil.example:443"));
    bad_host.insert(
        "x-telegram-bot-api-secret-token",
        HeaderValue::from_static("top-secret-42"),
    );
    let bad_ctx = InboundWebhookCtx {
        path: "/webhook/bot-7",
        path_params: &params,
        headers: &bad_host,
    };
    let err = verifier
        .verify_and_claim(&bad_ctx, b"{}", "bot-7", "upd-1")
        .await
        .unwrap_err();
    assert_eq!(err, InboundWebhookError::HostNotAllowed);
    assert_eq!(AppErr::from(err).status(), StatusCode::NOT_FOUND);

    // 密钥错误 -> 401。
    let mut bad_secret = HeaderMap::new();
    bad_secret.insert(HOST, HeaderValue::from_static("hooks.example.com:8443"));
    bad_secret.insert(
        "x-telegram-bot-api-secret-token",
        HeaderValue::from_static("wrong"),
    );
    let err = verifier
        .verify_and_claim(
            &InboundWebhookCtx {
                path: "/webhook/bot-7",
                path_params: &params,
                headers: &bad_secret,
            },
            b"{}",
            "bot-7",
            "upd-1",
        )
        .await
        .unwrap_err();
    assert!(matches!(err, InboundWebhookError::InvalidSignature(_)));
    assert_eq!(AppErr::from(err).status(), StatusCode::UNAUTHORIZED);

    // 正常 Host + 正确密钥：首次 Claimed，二次 Duplicate。
    let mut ok_headers = HeaderMap::new();
    ok_headers.insert(HOST, HeaderValue::from_static("HOOKS.EXAMPLE.COM:443"));
    ok_headers.insert(
        "x-telegram-bot-api-secret-token",
        HeaderValue::from_static("top-secret-42"),
    );
    let ok_ctx = InboundWebhookCtx {
        path: "/webhook/bot-7",
        path_params: &params,
        headers: &ok_headers,
    };
    assert_eq!(
        verifier
            .verify_and_claim(&ok_ctx, b"{}", "bot-7", "upd-1")
            .await
            .unwrap(),
        InboundClaimOutcome::Claimed
    );
    assert_eq!(
        verifier
            .verify_and_claim(&ok_ctx, b"{}", "bot-7", "upd-1")
            .await
            .unwrap(),
        InboundClaimOutcome::Duplicate
    );
}

#[test]
fn hmac_mode_verifies_signed_payload_and_rejects_tamper() {
    let secret = "hmac-inbound-secret-123456";
    let signer = WebhookSigner::with_scheme(WebhookScheme::Kxed, secret).unwrap();
    let body = br#"{"event":"paid"}"#;
    let headers = signer.sign_at(body, 1_700_000_000, "evt-1");
    let cred = InboundWebhookCredential::hmac(WebhookScheme::Kxed, secret);

    verify_inbound_webhook_at(&headers, body, &cred, 1_700_000_010).unwrap();
    assert!(matches!(
        verify_inbound_webhook_at(&headers, br#"{"event":"tampered"}"#, &cred, 1_700_000_010),
        Err(InboundWebhookError::InvalidSignature(_))
    ));
}

#[cfg(all(feature = "webhook-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sql_inbound_dedupe_store_and_tx_claim_detect_duplicates() {
    use sea_orm::TransactionTrait;

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlInboundDedupeStore::migrate(&db).await.unwrap();
    let store = SqlInboundDedupeStore::new(db.clone());
    assert_eq!(
        store
            .claim("bot-1", "100", Duration::from_secs(60))
            .await
            .unwrap(),
        InboundClaimOutcome::Claimed
    );
    assert_eq!(
        store
            .claim("bot-1", "100", Duration::from_secs(60))
            .await
            .unwrap(),
        InboundClaimOutcome::Duplicate
    );

    let now_ms = kxed_utils::time::now_unix_ms_i64();
    let tx = db.begin().await.unwrap();
    assert_eq!(
        claim_inbound_dedupe_in_tx(
            &tx,
            WEBHOOK_INBOUND_DEDUPE_TABLE,
            "bot-1",
            "101",
            now_ms,
            now_ms + 60_000
        )
        .await
        .unwrap(),
        InboundClaimOutcome::Claimed
    );
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .claim("bot-1", "101", Duration::from_secs(60))
            .await
            .unwrap(),
        InboundClaimOutcome::Duplicate
    );
}

#[cfg(all(feature = "webhook-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sql_inbound_dedupe_prunes_expired_rows_reclaims_expired_keys_and_links_prefix() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let store = SqlInboundDedupeStore::with_table_prefix(db.clone(), "acme").unwrap();
    assert_eq!(store.table(), "acme_webhook_inbound_dedupe");
    SqlInboundDedupeStore::migrate_table(&db, store.table())
        .await
        .unwrap();

    // 插入 2 条已过期与 1 条未过期记录。
    assert_eq!(
        claim_inbound_dedupe_in_tx(&db, store.table(), "s", "exp-1", 100, 200)
            .await
            .unwrap(),
        InboundClaimOutcome::Claimed
    );
    assert_eq!(
        claim_inbound_dedupe_in_tx(&db, store.table(), "s", "exp-2", 100, 250)
            .await
            .unwrap(),
        InboundClaimOutcome::Claimed
    );
    assert_eq!(
        claim_inbound_dedupe_in_tx(&db, store.table(), "s", "live-1", 100, 10_000)
            .await
            .unwrap(),
        InboundClaimOutcome::Claimed
    );

    // 未过期前重复抢占返回 Duplicate；过期后可原子续期重新占领。
    assert_eq!(
        claim_inbound_dedupe_in_tx(&db, store.table(), "s", "live-1", 300, 10_000)
            .await
            .unwrap(),
        InboundClaimOutcome::Duplicate
    );
    assert_eq!(
        claim_inbound_dedupe_in_tx(&db, store.table(), "s", "exp-1", 300, 5_000)
            .await
            .unwrap(),
        InboundClaimOutcome::Claimed
    );

    // 批量清理只删除仍处于过期状态的 exp-2，不误删已续期的 exp-1 与 live-1。
    let pruned = store.prune_expired(300, 10).await.unwrap();
    assert_eq!(pruned, 1);
    assert_eq!(store.prune_expired(300, 10).await.unwrap(), 0);
    assert_eq!(
        claim_inbound_dedupe_in_tx(&db, store.table(), "s", "exp-2", 301, 5_000)
            .await
            .unwrap(),
        InboundClaimOutcome::Claimed
    );
}
