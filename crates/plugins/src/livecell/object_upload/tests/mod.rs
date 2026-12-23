mod direct;
mod keys;
mod late_write;
mod mirror;

use super::*;
use kxed_livecell::LiveErrorKind;
use object_store::memory::InMemory;
use object_store::ObjectStoreExt;

fn token_key(byte: u8) -> UploadTokenKey {
    UploadTokenKey::from_secret(&[byte; 32]).unwrap()
}

fn uploads_over(store: Arc<dyn ObjectStore>, byte: u8) -> ObjectStoreUploads {
    ObjectStoreUploads::new(store, "uploads", token_key(byte)).unwrap()
}

fn uploads() -> ObjectStoreUploads {
    uploads_over(Arc::new(InMemory::new()), 1)
}

fn request(name: &str, bytes: &[u8]) -> UploadRequest {
    request_by(name, bytes, Viewer::anonymous())
}

fn request_by(name: &str, bytes: &[u8], viewer: Viewer) -> UploadRequest {
    UploadRequest {
        page: "0123456789abcdef0123456789abcdef".to_string(),
        field: "attachment".to_string(),
        name: name.to_string(),
        content_type: "application/pdf".to_string(),
        bytes: bytes.to_vec(),
        viewer,
    }
}

fn anonymous() -> Viewer {
    Viewer::anonymous()
}

#[tokio::test]
async fn an_upload_reads_back_from_its_token_under_the_prefix() {
    let uploads = uploads();
    let file = uploads
        .put(request("Q3 report.pdf", b"%PDF"))
        .await
        .unwrap();
    assert_eq!(file.size, 4);
    assert_eq!(file.name, "Q3 report.pdf");
    let token = file.token.as_str();
    assert!(
        token.starts_with("uploads/0123456789abcdef0123456789abcdef/"),
        "{token}"
    );
    let (object, seal) = token.rsplit_once('/').unwrap();
    assert!(object.ends_with("-Q3_report.pdf"), "{token}");
    let (_, mac) = seal.rsplit_once('.').unwrap();
    assert_eq!(mac.len(), 64, "{token}");
    assert_eq!(
        uploads.get(token, &anonymous()).await.unwrap(),
        Bytes::from_static(b"%PDF")
    );
    assert_eq!(
        uploads.handler().declared_locality(),
        UploadLocality::Shared
    );
}

#[tokio::test]
async fn names_and_tokens_cannot_leave_the_prefix() {
    let uploads = uploads();
    let file = uploads
        .put(request("../../etc/passwd", b"x"))
        .await
        .unwrap();
    let segments: Vec<_> = file.token.split('/').collect();
    assert_eq!(segments.len(), 4, "{}", file.token);
    assert!(!segments.contains(&".."), "{}", file.token);
    for reference in [
        "uploads/../secrets/key",
        "uploads/./x",
        "other/file",
        "uploads",
        "/etc/passwd",
        "uploads//x",
    ] {
        let signed = uploads.token_key.sign(reference, &anonymous());
        let error = uploads.get(&signed, &anonymous()).await.unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::NotFound, "{reference}");
    }
    let empty = uploads.get("", &anonymous()).await.unwrap_err();
    assert_eq!(empty.kind(), LiveErrorKind::NotFound);
    assert_eq!(sanitize("..."), "file");
    assert_eq!(sanitize(".env"), "env");
    assert_eq!(sanitize(&"a".repeat(500)).len(), MAX_NAME_CHARS);
}

#[tokio::test]
async fn discard_removes_the_object_and_tolerates_a_second_call() {
    let uploads = uploads();
    let file = uploads.put(request("a.txt", b"a")).await.unwrap();
    let token = file.token.clone();
    uploads
        .discard(file.clone(), Viewer::anonymous())
        .await
        .unwrap();
    let gone = uploads.get(&token, &anonymous()).await.unwrap_err();
    assert_eq!(gone.kind(), LiveErrorKind::NotFound);
    uploads.discard(file, Viewer::anonymous()).await.unwrap();
}

/// 拿到对象 key（如预签名 URL 的路径）不等于拿到 token：未签名、篡改过或跨租户的 token 无法读取或删除对象。
#[tokio::test]
async fn tokens_bind_to_the_issuing_key_and_tenant() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let uploads = uploads_over(store.clone(), 1);
    let tenant_b = Viewer::authenticated("bob").with_tenant("b");
    let colleague = Viewer::authenticated("carol").with_tenant("b");
    let tenant_a = Viewer::authenticated("alice").with_tenant("a");
    let file = uploads
        .put(request_by("plan.pdf", b"%PDF", tenant_b.clone()))
        .await
        .unwrap();
    let (object, _) = file.token.rsplit_once('/').unwrap();
    assert!(uploads.accepts(&file.token, &colleague));
    assert!(uploads.verifier()(&file.token, &tenant_b));
    assert!(!uploads.accepts(&file.token, &tenant_a));
    assert!(!uploads.verifier()(&file.token, &tenant_a));
    assert!(!uploads.accepts(object, &tenant_b));
    for (token, viewer) in [(object, &tenant_b), (file.token.as_str(), &tenant_a)] {
        let error = uploads.get(token, viewer).await.unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::NotFound, "{token}");
        let error = uploads
            .signed_url(token, viewer, Duration::from_secs(60))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::NotFound, "{token}");
    }
    let error = uploads.discard(file.clone(), tenant_a).await.unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::NotFound);
    let restarted = uploads_over(store.clone(), 1);
    assert_eq!(
        restarted.get(&file.token, &colleague).await.unwrap(),
        Bytes::from_static(b"%PDF"),
        "another process with the same secret reads the token"
    );
    let rotated = uploads_over(store, 2);
    assert!(!rotated.accepts(&file.token, &tenant_b));
}

#[tokio::test]
async fn timeouts_and_server_failures_are_unavailable_and_the_rest_is_final() {
    let short = uploads().with_timeout(Duration::from_millis(10));
    let stalled = short
        .client
        .bounded(std::future::pending::<object_store::Result<()>>())
        .await
        .map_err(store_error)
        .unwrap_err();
    assert_eq!(stalled.kind(), LiveErrorKind::Unavailable);
    let generic = ObjectStoreError::Store(object_store::Error::Generic {
        store: "S3",
        source: "HTTP 503 Service Unavailable".into(),
    });
    assert_eq!(store_error(generic).kind(), LiveErrorKind::Unavailable);
    let missing = ObjectStoreError::Store(object_store::Error::NotFound {
        path: "uploads/x".to_string(),
        source: "404".into(),
    });
    assert_eq!(store_error(missing).kind(), LiveErrorKind::NotFound);
    let denied = ObjectStoreError::Store(object_store::Error::PermissionDenied {
        path: "uploads/x".to_string(),
        source: "403".into(),
    });
    assert_eq!(store_error(denied).kind(), LiveErrorKind::Internal);
    let plain = uploads();
    let token = plain.token_key.sign("uploads/p/x", &anonymous());
    let unsigned = plain
        .signed_url(&token, &anonymous(), Duration::from_secs(60))
        .await
        .unwrap_err();
    assert_eq!(unsigned.kind(), LiveErrorKind::Internal);
}

/// procedure 的 `UploadRef` 与页面上传同一把密钥：页面上传的令牌对同 guard、同租户的调用方身份有效，跨 guard 或跨租户一律拒绝。
#[tokio::test]
async fn procedure_upload_tokens_follow_the_page_upload_rules() {
    use kxed_runtime::procedure::UploadService;
    let uploads = uploads();
    let file = uploads
        .put(request_by(
            "plan.pdf",
            b"%PDF",
            Viewer::authenticated("bob")
                .with_guard("web")
                .with_tenant("b"),
        ))
        .await
        .unwrap();
    let guard = kxed_core::GuardName::new("web").unwrap();
    let staff = kxed_core::GuardName::new("staff").unwrap();
    let identity = |guard: kxed_core::GuardName, subject: &str, tenant: &str| {
        kxed_core::Identity::new(guard, subject, "session")
            .unwrap()
            .with_tenant(tenant)
            .unwrap()
    };
    assert!(UploadService::accepts(
        &uploads,
        &file.token,
        &identity(guard.clone(), "carol", "b")
    ));
    assert!(!UploadService::accepts(
        &uploads,
        &file.token,
        &identity(guard.clone(), "carol", "a")
    ));
    assert!(!UploadService::accepts(
        &uploads,
        &file.token,
        &identity(staff, "bob", "b")
    ));
    for bad_size in [0, uploads.direct_max_bytes() + 1] {
        let rejected = UploadService::begin(
            &uploads,
            &identity(guard.clone(), "bob", "b"),
            "a.txt",
            bad_size,
        )
        .await
        .unwrap_err();
        assert_eq!(rejected.code(), Some("rpc_upload_rejected"));
    }
    let bad_name = UploadService::begin(&uploads, &identity(guard.clone(), "bob", "b"), "", 4)
        .await
        .unwrap_err();
    assert_eq!(bad_name.code(), Some("rpc_upload_rejected"));
    let unsigned = UploadService::begin(&uploads, &identity(guard, "bob", "b"), "a.txt", 4)
        .await
        .unwrap_err();
    assert_eq!(unsigned.code(), Some("rpc_upload_unsupported"));
}

#[tokio::test]
async fn oversized_stored_objects_are_refused_before_reading_bytes() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let mut uploads = uploads_over(store.clone(), 1);
    uploads.direct_max_bytes = 4;
    let key = object_store::path::Path::from("uploads/p/oversized.bin");
    store
        .put(&key, object_store::PutPayload::from_static(b"12345"))
        .await
        .unwrap();
    let token = uploads.token_key.sign(key.as_ref(), &anonymous());
    let error = uploads.get(&token, &anonymous()).await.unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Invalid);
}

#[cfg(feature = "livecell-sdui")]
#[tokio::test]
async fn a_token_with_an_uppercase_file_name_resolves_in_a_rich_text_body() {
    use kxed_livecell::sdui::{Infolist, TextEntry};
    let file = uploads().put(request("IMG_0001.JPG", b"x")).await.unwrap();
    let body = format!("<img src=\"media:{}\">", file.token);
    let html = Infolist::make(serde_json::json!({ "body": body }))
        .entry(TextEntry::make("body").rich_text("", "/media/{token}?v=1"))
        .render_to_string();
    let whole = format!("src=&quot;/media/{}?v=1&quot;", file.token);
    assert!(html.contains(&whole), "{html}");
}
