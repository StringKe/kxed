//! 演示 `FileUpload::direct()` 的同源存储：进程内对象存储加一个把签名 URL 指回本进程的签名器，浏览器的 PUT 落在 `/demo-storage/<key>`，每个 URL 只能用一次。
//! 生产环境用 `LivecellPlugin::with_object_store_uploads()` 接 S3，签名 URL 直接指向存储。

mod budget;

use budget::{Budget, Grants};
use kxed::axum::body::Bytes;
use kxed::axum::http::header::CONTENT_TYPE;
use kxed::axum::http::{HeaderMap, StatusCode};
use kxed::plugin::{Plugin, PluginResult, PluginRun};
use kxed::plugins::livecell::{ObjectStoreUploads, UploadTokenKey, Viewer};
use kxed::plugins::object_store::object_store::memory::InMemory;
use kxed::plugins::object_store::object_store::path::Path;
use kxed::plugins::object_store::object_store::signer::{Method, SignedUrlOptions, Signer, Url};
use kxed::plugins::object_store::object_store::{self, ObjectStore, ObjectStoreExt, PutPayload};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(crate) const ROUTE: &str = "/demo-storage/{*key}";
pub(crate) const MAX_OBJECT_BYTES: usize = 5 * 1024 * 1024;
static UPLOADS: OnceLock<ObjectStoreUploads> = OnceLock::new();

/// `FileUpload::verify_token` 用它：只认本进程为这个 viewer 的租户签发的 token。
pub(crate) fn accepts(token: &str, viewer: &Viewer) -> bool {
    UPLOADS
        .get()
        .is_some_and(|uploads| uploads.accepts(token, viewer))
}

#[derive(Clone, Default)]
pub(crate) struct DemoStorage {
    store: Arc<InMemory>,
    grants: Arc<Mutex<Grants>>,
    budget: Arc<Mutex<Budget>>,
    origin: Arc<OnceLock<Url>>,
}

impl DemoStorage {
    /// token 密钥每次启动随机生成：演示存储在内存里，重启后旧文件本来就不在了。
    pub(crate) fn uploads(&self) -> std::io::Result<ObjectStoreUploads> {
        let mut secret = [0u8; 32];
        std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, &mut secret)?;
        let key = UploadTokenKey::from_secret(&secret).expect("32-byte secret");
        let store: Arc<dyn ObjectStore> = self.store.clone();
        let uploads = ObjectStoreUploads::new(store, "uploads", key)
            .map_err(std::io::Error::other)?
            .with_signer(Arc::new(DemoSigner(self.clone())));
        Ok(UPLOADS.get_or_init(|| uploads).clone())
    }

    /// 浏览器的 PUT：单对象受上限保护，URL 必须未过期且只用一次，超出总字节或对象数预算时按 FIFO 淘汰最早对象。
    pub(crate) async fn put(&self, key: String, headers: HeaderMap, body: Bytes) -> StatusCode {
        let grant = self.grants.lock().expect("demo grants").take(&key);
        if body.len() > MAX_OBJECT_BYTES {
            return StatusCode::PAYLOAD_TOO_LARGE;
        }
        let declared = headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok());
        let Some(grant) = grant.filter(|grant| grant.expires > Instant::now()) else {
            return StatusCode::FORBIDDEN;
        };
        if declared != Some(grant.content_type.as_str()) {
            return StatusCode::FORBIDDEN;
        }
        let evicted = self
            .budget
            .lock()
            .expect("demo budget")
            .reserve(&key, body.len());
        for old in evicted {
            let _ = self.store.delete(&Path::from(old)).await;
        }
        match self
            .store
            .put(&Path::from(key.as_str()), PutPayload::from_bytes(body))
            .await
        {
            Ok(_) => StatusCode::OK,
            Err(_) => {
                self.budget.lock().expect("demo budget").rollback(&key);
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }

    fn sign(
        &self,
        method: Method,
        path: &Path,
        expires_in: Duration,
        options: &SignedUrlOptions,
    ) -> object_store::Result<Url> {
        let refused = |reason: &str| object_store::Error::NotSupported {
            source: reason.to_owned().into(),
        };
        let origin = self
            .origin
            .get()
            .ok_or_else(|| refused("demo storage origin is not known yet"))?;
        if method != Method::PUT {
            return Err(refused("demo storage only signs PUT"));
        }
        let content_type = options
            .signed_headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let url = origin
            .join(&format!("/demo-storage/{path}"))
            .map_err(|error| refused(&error.to_string()))?;
        self.grants.lock().expect("demo grants").issue(
            path.to_string(),
            content_type.to_owned(),
            Instant::now() + expires_in,
        );
        Ok(url)
    }
}

#[derive(Debug)]
struct DemoSigner(DemoStorage);

impl std::fmt::Debug for DemoStorage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("DemoStorage")
    }
}

type Signed<'a> = Pin<Box<dyn Future<Output = object_store::Result<Url>> + Send + 'a>>;

impl Signer for DemoSigner {
    fn signed_url<'life0, 'life1, 'async_trait>(
        &'life0 self,
        method: Method,
        path: &'life1 Path,
        expires_in: Duration,
    ) -> Signed<'async_trait>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        let signed = self
            .0
            .sign(method, path, expires_in, &SignedUrlOptions::default());
        Box::pin(async move { signed })
    }

    fn signed_url_opts<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        method: Method,
        path: &'life1 Path,
        expires_in: Duration,
        options: &'life2 SignedUrlOptions,
    ) -> Signed<'async_trait>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        let signed = self.0.sign(method, path, expires_in, options);
        Box::pin(async move { signed })
    }
}

/// 签名 URL 要带上浏览器访问本进程的地址：监听地址只有 start 时才从配置读得到。
pub(crate) struct DemoStoragePlugin(pub(crate) DemoStorage);

impl Plugin for DemoStoragePlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let bind: String = ctx.config_repository()?.get("server.http.bind")?;
        let origin = Url::parse(&format!("http://{bind}")).map_err(|error| error.to_string())?;
        let _ = self.0.origin.set(origin);
        Ok(())
    }
}
