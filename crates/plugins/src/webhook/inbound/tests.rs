use super::*;
use axum::http::header::HOST;
use axum::http::HeaderValue;
use kxed_core::crypto::WebhookScheme;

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

    let tx = db.begin().await.unwrap();
    assert_eq!(
        claim_inbound_dedupe_in_tx(
            &tx,
            WEBHOOK_INBOUND_DEDUPE_TABLE,
            "bot-1",
            "101",
            1_000,
            61_000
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
