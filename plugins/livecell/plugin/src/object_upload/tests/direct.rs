//! 直传授权与回报：签名器用本地签名的 S3 客户端，对象落在进程内存储，浏览器的 PUT 由 `put` 代替。

use super::{token_key, uploads};
use crate::object_upload::direct::{DirectRequest, DIRECT_URL_TTL};
use crate::object_upload::ObjectStoreUploads;
use kxed_livecell::{LiveErrorKind, Viewer};
use object_store::aws::AmazonS3Builder;
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use std::sync::Arc;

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
        content_type: "application/pdf",
        size,
        viewer,
    }
}

fn object_of(token: &str) -> Path {
    let (reference, _) = token.rsplit_once('/').unwrap();
    let (key, _) = reference.rsplit_once('/').unwrap();
    Path::from(key)
}

#[tokio::test]
async fn a_direct_upload_signs_size_and_type_and_completes_into_a_tenant_token() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let uploads = signing(store.clone());
    let viewer = Viewer::authenticated("alice").with_tenant("7");
    let grant = uploads
        .grant(&request(PDF.len() as u64, &viewer))
        .await
        .unwrap();
    assert_eq!(grant.content_type, "application/pdf");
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
    let object = object_of(&grant.token);
    assert!(
        object.as_ref().starts_with(&format!("uploads/{PAGE}/")),
        "{object}"
    );
    assert!(object.as_ref().ends_with("-Q3_report.pdf"), "{object}");
    assert!(grant.url.contains(object.as_ref()), "{}", grant.url);
    let missing = uploads
        .complete(&grant.token, PAGE, FIELD, "Q3 report.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(
        missing.kind(),
        LiveErrorKind::NotFound,
        "nothing was uploaded yet"
    );
    store
        .put(&object, PutPayload::from_static(PDF))
        .await
        .unwrap();
    let colleague = Viewer::authenticated("bob").with_tenant("7");
    let file = uploads
        .complete(&grant.token, PAGE, FIELD, "Q3 report.pdf", &colleague)
        .await
        .unwrap();
    assert_eq!(file.size, PDF.len() as u64);
    assert_eq!(file.name, "Q3 report.pdf");
    assert_eq!(file.content_type, "application/pdf");
    assert!(uploads.accepts(&file.token, &viewer));
    assert!(
        !uploads.accepts(&grant.token, &viewer),
        "a grant is not a stored-file token"
    );
    assert_eq!(
        uploads.get(&file.token, &viewer).await.unwrap().as_ref(),
        PDF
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
        .put(&object_of(&grant.token), PutPayload::from_static(PDF))
        .await
        .unwrap();
    let (reference, mac) = grant.token.rsplit_once('/').unwrap();
    let (key, size) = reference.rsplit_once('/').unwrap();
    let resized = format!("{key}/{}/{mac}", size.parse::<u64>().unwrap() + 1);
    let moved = format!("uploads/{PAGE}/other.pdf/{size}/{mac}");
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
    let rotated = ObjectStoreUploads::new(store, "uploads", token_key(2)).unwrap();
    let error = rotated
        .complete(&grant.token, PAGE, FIELD, "a.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::NotFound);
    let outside = uploads
        .token_key
        .sign_scoped("elsewhere/x.pdf/3", &[PAGE, FIELD], &viewer);
    let error = uploads
        .complete(&outside, PAGE, FIELD, "a.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(
        error.kind(),
        LiveErrorKind::NotFound,
        "a grant outside the prefix"
    );
}

#[tokio::test]
async fn an_object_of_another_size_is_deleted_and_rejected() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let uploads = signing(store.clone());
    let viewer = Viewer::anonymous();
    let grant = uploads.grant(&request(4, &viewer)).await.unwrap();
    let object = object_of(&grant.token);
    store
        .put(&object, PutPayload::from_static(PDF))
        .await
        .unwrap();
    let error = uploads
        .complete(&grant.token, PAGE, FIELD, "a.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Invalid);
    assert!(
        store.head(&object).await.is_err(),
        "the mismatched object is deleted"
    );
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
    let mut odd = request(4, &viewer);
    odd.content_type = "text/html; charset=utf-8";
    let grant = uploads.grant(&odd).await.unwrap();
    assert_eq!(grant.content_type, "application/octet-stream");
}
