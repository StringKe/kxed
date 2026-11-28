//! 直传授权与回报：签名器用本地签名的 S3 客户端，对象落在进程内存储，浏览器的 PUT 由 `put` 代替。

use super::{token_key, uploads};
use crate::livecell::object_upload::direct::{DirectRequest, DIRECT_URL_TTL};
use crate::livecell::object_upload::ObjectStoreUploads;
use kxed_livecell::{LiveErrorKind, Viewer};
use object_store::aws::AmazonS3Builder;
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use std::sync::Arc;
use std::time::Duration;

const PAGE: &str = "0123456789abcdef0123456789abcdef";
const FIELD: &str = "field:attachment";
const PDF: &[u8] = b"%PDF-1.7 direct";

fn signing(store: Arc<dyn ObjectStore>) -> ObjectStoreUploads {
    let s3 = AmazonS3Builder::new()
        .with_bucket_name("media")
        .with_region("us-east-1")
        .with_endpoint("http://127.0.0.1:9")
        .with_allow_http(true)
        .with_access_key_id("direct")
        .with_secret_access_key("direct-secret")
        .build()
        .unwrap();
    ObjectStoreUploads::new(store, "uploads", token_key(1))
        .unwrap()
        .with_signer(Arc::new(s3))
}

fn request<'a>(size: u64, viewer: &'a Viewer) -> DirectRequest<'a> {
    DirectRequest {
        page: PAGE,
        field: FIELD,
        name: "Q3 report.pdf",
        size,
        viewer,
    }
}

fn staged_of(token: &str) -> Path {
    let (reference, _) = token.rsplit_once('/').unwrap();
    let (key, _) = reference.rsplit_once('/').unwrap();
    Path::from(key)
}

fn final_of(token: &str) -> Path {
    Path::from(token.rsplit_once('/').unwrap().0)
}

/// 浏览器只能写暂存前缀：回报复制出服务端新生成的最终对象并删掉暂存，之后再写暂存 key 改不到已提交的文件。
#[tokio::test]
async fn a_direct_upload_lands_in_staging_and_completes_into_a_fresh_final_object() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let uploads = signing(store.clone());
    let viewer = Viewer::authenticated("alice").with_tenant("7");
    let grant = uploads
        .grant(&request(PDF.len() as u64, &viewer))
        .await
        .unwrap();
    assert_eq!(grant.content_type, "application/octet-stream");
    assert!(
        grant
            .url
            .contains("X-Amz-SignedHeaders=content-type%3Bhost"),
        "{}",
        grant.url
    );
    assert!(
        grant
            .url
            .contains(&format!("X-Amz-Expires={}", DIRECT_URL_TTL.as_secs())),
        "{}",
        grant.url
    );
    let staged = staged_of(&grant.token);
    assert!(
        staged
            .as_ref()
            .starts_with(&format!("uploads/_staging/{PAGE}/")),
        "{staged}"
    );
    assert!(staged.as_ref().ends_with("-Q3_report.pdf"), "{staged}");
    assert!(grant.url.contains(staged.as_ref()), "{}", grant.url);
    let missing = uploads
        .complete(&grant.token, PAGE, FIELD, "Q3 report.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(
        missing.kind(),
        LiveErrorKind::NotFound,
        "nothing was put yet"
    );
    store
        .put(&staged, PutPayload::from_static(PDF))
        .await
        .unwrap();
    let colleague = Viewer::authenticated("bob").with_tenant("7");
    let file = uploads
        .complete(&grant.token, PAGE, FIELD, "Q3 report.pdf", &colleague)
        .await
        .unwrap();
    assert_eq!(file.size, PDF.len() as u64);
    assert_eq!(file.content_type, "application/pdf");
    let committed = final_of(&file.token);
    assert!(
        committed.as_ref().starts_with(&format!("uploads/{PAGE}/")),
        "{committed}"
    );
    assert!(store.head(&staged).await.is_err(), "staging is deleted");
    assert!(uploads.accepts(&file.token, &viewer));
    assert!(!uploads.accepts(&grant.token, &viewer));

    store
        .put(&staged, PutPayload::from_static(b"<html>swapped"))
        .await
        .unwrap();
    assert_eq!(
        uploads.get(&file.token, &viewer).await.unwrap().as_ref(),
        PDF,
        "a later PUT to the still valid staging URL does not reach the committed file"
    );
    let url = uploads
        .signed_url(&file.token, &viewer, Duration::from_secs(60))
        .await
        .unwrap();
    assert!(
        url.contains("response-content-disposition=attachment"),
        "{url}"
    );
}

/// 授权 token 只对签发时的 page、字段与租户有效；改过任何一段、换个租户或换把 key 都按不存在处理。
#[tokio::test]
async fn tampered_or_cross_tenant_grants_are_not_found() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let uploads = signing(store.clone());
    let viewer = Viewer::authenticated("alice").with_tenant("7");
    let grant = uploads
        .grant(&request(PDF.len() as u64, &viewer))
        .await
        .unwrap();
    store
        .put(&staged_of(&grant.token), PutPayload::from_static(PDF))
        .await
        .unwrap();
    let (reference, mac) = grant.token.rsplit_once('/').unwrap();
    let (key, size) = reference.rsplit_once('/').unwrap();
    let resized = format!("{key}/{}/{mac}", size.parse::<u64>().unwrap() + 1);
    let moved = format!("uploads/_staging/{PAGE}/other.pdf/{size}/{mac}");
    let bare = format!("{key}/{mac}");
    let plain = uploads.token_key.sign(reference, &viewer);
    let other_tenant = Viewer::authenticated("alice").with_tenant("9");
    let cases = [
        (grant.token.as_str(), PAGE, FIELD, &other_tenant),
        (grant.token.as_str(), PAGE, FIELD, &Viewer::anonymous()),
        (
            grant.token.as_str(),
            "fedcba9876543210fedcba9876543210",
            FIELD,
            &viewer,
        ),
        (grant.token.as_str(), PAGE, "field:avatar", &viewer),
        (resized.as_str(), PAGE, FIELD, &viewer),
        (moved.as_str(), PAGE, FIELD, &viewer),
        (bare.as_str(), PAGE, FIELD, &viewer),
        (plain.as_str(), PAGE, FIELD, &viewer),
        (key, PAGE, FIELD, &viewer),
        ("", PAGE, FIELD, &viewer),
    ];
    for (token, page, field, who) in cases {
        let error = uploads
            .complete(token, page, field, "a.pdf", who)
            .await
            .unwrap_err();
        assert_eq!(
            error.kind(),
            LiveErrorKind::NotFound,
            "{token} {page} {field}"
        );
    }
    let rotated = ObjectStoreUploads::new(store.clone(), "uploads", token_key(2)).unwrap();
    let error = rotated
        .complete(&grant.token, PAGE, FIELD, "a.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::NotFound);
    let committed = format!("uploads/{PAGE}/x.pdf");
    store
        .put(
            &Path::from(committed.as_str()),
            PutPayload::from_static(PDF),
        )
        .await
        .unwrap();
    for reference in [format!("{committed}/15"), "elsewhere/x.pdf/3".to_string()] {
        let outside = uploads
            .token_key
            .sign_scoped(&reference, &[PAGE, FIELD], &viewer);
        let error = uploads
            .complete(&outside, PAGE, FIELD, "a.pdf", &viewer)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::NotFound, "{reference}");
    }
}

#[tokio::test]
async fn an_object_of_another_size_is_deleted_and_rejected() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let uploads = signing(store.clone());
    let viewer = Viewer::anonymous();
    let grant = uploads.grant(&request(4, &viewer)).await.unwrap();
    let staged = staged_of(&grant.token);
    store
        .put(&staged, PutPayload::from_static(PDF))
        .await
        .unwrap();
    let error = uploads
        .complete(&grant.token, PAGE, FIELD, "a.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Invalid);
    assert!(store.head(&staged).await.is_err(), "staging is deleted");
    let prefix = Path::from(format!("uploads/{PAGE}"));
    let left = store.list_with_delimiter(Some(&prefix)).await.unwrap();
    assert!(left.objects.is_empty(), "the mismatched copy is deleted");
}

#[tokio::test]
async fn grants_need_a_signer_and_a_size_within_the_limit() {
    let viewer = Viewer::anonymous();
    let unsigned = uploads().grant(&request(4, &viewer)).await.unwrap_err();
    assert_eq!(unsigned.kind(), LiveErrorKind::Internal);
    let uploads = signing(Arc::new(InMemory::new()));
    for size in [0, uploads.direct_max_bytes() + 1] {
        let error = uploads.grant(&request(size, &viewer)).await.unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::Invalid, "{size}");
    }
}

#[tokio::test]
async fn a_direct_grant_completes_at_most_once_even_under_concurrent_or_replayed_requests() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let uploads = signing(store.clone());
    let viewer = Viewer::authenticated("alice")
        .with_guard("member")
        .with_tenant("7");
    let grant = uploads
        .grant(&request(PDF.len() as u64, &viewer))
        .await
        .unwrap();
    let staged = staged_of(&grant.token);
    store
        .put(&staged, PutPayload::from_static(PDF))
        .await
        .unwrap();

    let (first, second) = tokio::join!(
        uploads.complete(&grant.token, PAGE, FIELD, "Q3 report.pdf", &viewer),
        uploads.complete(&grant.token, PAGE, FIELD, "Q3 report.pdf", &viewer),
    );
    assert_eq!(
        usize::from(first.is_ok()) + usize::from(second.is_ok()),
        1,
        "only one concurrent completion succeeds"
    );
    let rejected = first.err().or_else(|| second.err()).unwrap();
    assert_eq!(rejected.kind(), LiveErrorKind::NotFound);

    store
        .put(&staged, PutPayload::from_static(PDF))
        .await
        .unwrap();
    let replayed = uploads
        .complete(&grant.token, PAGE, FIELD, "Q3 report.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(replayed.kind(), LiveErrorKind::NotFound);
    let prefix = Path::from(format!("uploads/{PAGE}"));
    let committed = store.list_with_delimiter(Some(&prefix)).await.unwrap();
    assert_eq!(committed.objects.len(), 1);
}
