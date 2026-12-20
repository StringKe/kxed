use super::super::{ObjectStoreClient, ObjectStoreError, ObjectStoreMirrorPolicy};
use futures_util::stream::BoxStream;
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{
    Attribute, AttributeValue, Attributes, CopyOptions, GetOptions, GetResult, ListResult,
    MultipartUpload, ObjectMeta, ObjectStore, ObjectStoreExt, PutMultipartOptions, PutOptions,
    PutPayload, PutResult, Result,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Default)]
struct FirstPutHangs {
    inner: InMemory,
    hung: Arc<AtomicBool>,
}

impl std::fmt::Display for FirstPutHangs {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "FirstPutHangs({})", self.inner)
    }
}

#[async_trait::async_trait]
impl ObjectStore for FirstPutHangs {
    async fn put_opts(
        &self,
        path: &Path,
        payload: PutPayload,
        opts: PutOptions,
    ) -> Result<PutResult> {
        if !self.hung.swap(true, Ordering::SeqCst) {
            return std::future::pending().await;
        }
        self.inner.put_opts(path, payload, opts).await
    }

    async fn put_multipart_opts(
        &self,
        path: &Path,
        opts: PutMultipartOptions,
    ) -> Result<Box<dyn MultipartUpload>> {
        self.inner.put_multipart_opts(path, opts).await
    }

    async fn get_opts(&self, path: &Path, options: GetOptions) -> Result<GetResult> {
        self.inner.get_opts(path, options).await
    }

    fn delete_stream(
        &self,
        paths: BoxStream<'static, Result<Path>>,
    ) -> BoxStream<'static, Result<Path>> {
        self.inner.delete_stream(paths)
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, Result<ObjectMeta>> {
        self.inner.list(prefix)
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> Result<ListResult> {
        self.inner.list_with_delimiter(prefix).await
    }

    async fn copy_opts(&self, from: &Path, to: &Path, options: CopyOptions) -> Result<()> {
        self.inner.copy_opts(from, to, options).await
    }
}

#[tokio::test]
async fn put_with_headers_passes_content_type_and_cache_control() {
    let client = ObjectStoreClient::memory();

    let html = Path::from("sites/demo/index.html");
    client
        .put_with_headers(
            &html,
            "<h1>hello</h1>",
            Some("text/html; charset=utf-8"),
            Some("public, max-age=300"),
        )
        .await
        .unwrap();
    let result = client.store().get(&html).await.unwrap();
    assert_eq!(
        result.attributes.get(&Attribute::ContentType),
        Some(&AttributeValue::from("text/html; charset=utf-8"))
    );
    assert_eq!(
        result.attributes.get(&Attribute::CacheControl),
        Some(&AttributeValue::from("public, max-age=300"))
    );
    assert_eq!(result.bytes().await.unwrap().as_ref(), b"<h1>hello</h1>");

    let css = Path::from("sites/demo/app.css");
    client
        .put_with_headers(&css, "body{}", Some("text/css"), None)
        .await
        .unwrap();
    let css_res = client.store().get(&css).await.unwrap();
    assert_eq!(
        css_res.attributes.get(&Attribute::ContentType),
        Some(&AttributeValue::from("text/css"))
    );
    assert_eq!(css_res.attributes.get(&Attribute::CacheControl), None);

    let bin = Path::from("sites/demo/data.bin");
    client
        .put_with_headers(&bin, "raw", None, Some("no-store"))
        .await
        .unwrap();
    let bin_res = client.store().get(&bin).await.unwrap();
    assert_eq!(bin_res.attributes.get(&Attribute::ContentType), None);
    assert_eq!(
        bin_res.attributes.get(&Attribute::CacheControl),
        Some(&AttributeValue::from("no-store"))
    );

    let plain = Path::from("sites/demo/plain.txt");
    client
        .put_with_headers(&plain, "plain", None, None)
        .await
        .unwrap();
    let plain_res = client.store().get(&plain).await.unwrap();
    assert!(plain_res.attributes.is_empty());
    assert_eq!(plain_res.bytes().await.unwrap().as_ref(), b"plain");
}

#[tokio::test]
async fn existing_put_preserves_behavior_with_empty_attributes() {
    let client = ObjectStoreClient::memory();
    let path = Path::from("legacy/file.txt");
    client.put(&path, "legacy-content").await.unwrap();

    assert_eq!(client.get(&path).await.unwrap().as_ref(), b"legacy-content");
    let raw = client.store().get(&path).await.unwrap();
    assert!(raw.attributes.is_empty());
}

#[tokio::test]
async fn put_with_headers_propagates_attributes_to_mirror_and_across_retry() {
    let mirror = ObjectStoreClient::memory();
    let primary = ObjectStoreClient::memory().with_mirror(
        "primary",
        mirror.clone(),
        ObjectStoreMirrorPolicy::Fail,
    );
    let path = Path::from("releases/r1/app.js");
    primary
        .put_with_headers(
            &path,
            "console.log(1)",
            Some("application/javascript"),
            Some("public, max-age=31536000, immutable"),
        )
        .await
        .unwrap();

    let mirrored = mirror.store().get(&path).await.unwrap();
    assert_eq!(
        mirrored.attributes.get(&Attribute::ContentType),
        Some(&AttributeValue::from("application/javascript"))
    );
    assert_eq!(
        mirrored.attributes.get(&Attribute::CacheControl),
        Some(&AttributeValue::from("public, max-age=31536000, immutable"))
    );
    assert_eq!(mirrored.bytes().await.unwrap().as_ref(), b"console.log(1)");

    let direct_path = Path::from("releases/r1/style.css");
    let mut attrs = Attributes::new();
    attrs.insert(Attribute::ContentType, AttributeValue::from("text/css"));
    primary
        .mirrored_store()
        .put_opts(
            &direct_path,
            PutPayload::from_static(b"a{}"),
            PutOptions {
                attributes: attrs,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let direct_mirrored = mirror.store().get(&direct_path).await.unwrap();
    assert_eq!(
        direct_mirrored.attributes.get(&Attribute::ContentType),
        Some(&AttributeValue::from("text/css"))
    );

    let flaky = FirstPutHangs::default();
    let hung = flaky.hung.clone();
    let flaky_mirror =
        ObjectStoreClient::new(Arc::new(flaky)).with_timeout(Duration::from_millis(50));
    let retry_primary = ObjectStoreClient::memory().with_mirror(
        "primary",
        flaky_mirror.clone(),
        ObjectStoreMirrorPolicy::Fail,
    );
    let retry_path = Path::from("releases/r2/index.html");
    retry_primary
        .put_with_headers(
            &retry_path,
            "<html>ok</html>",
            Some("text/html"),
            Some("public, max-age=60"),
        )
        .await
        .unwrap();
    assert!(hung.load(Ordering::SeqCst));
    let retried = flaky_mirror.store().get(&retry_path).await.unwrap();
    assert_eq!(
        retried.attributes.get(&Attribute::ContentType),
        Some(&AttributeValue::from("text/html"))
    );
    assert_eq!(
        retried.attributes.get(&Attribute::CacheControl),
        Some(&AttributeValue::from("public, max-age=60"))
    );
    assert_eq!(retried.bytes().await.unwrap().as_ref(), b"<html>ok</html>");
}

#[tokio::test]
async fn put_with_headers_respects_read_only_scope() {
    let ro = ObjectStoreClient::memory().scoped(&Path::from("ro"), true);
    let err = ro
        .put_with_headers(&Path::from("index.html"), "nope", Some("text/html"), None)
        .await
        .unwrap_err();
    assert!(matches!(err, ObjectStoreError::ReadOnly));
}
