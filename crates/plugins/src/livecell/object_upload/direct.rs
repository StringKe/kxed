//! `FileUpload::direct()` 的浏览器直传：字节从浏览器直接 PUT 进暂存前缀，不经过本进程。
//! 签名 PUT 不限制长度且有效期内可重复写入，暂存对象不直接写入字段：回报时先复制到服务端生成的最终 key，再按最终对象核对大小与上限。

use super::{mirror_failed, sanitize, ObjectStoreUploads};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, Method};
use kxed_livecell::{LiveError, LiveResult, UploadedFile, Viewer};
use object_store::path::Path;
use object_store::signer::SignedUrlOptions;
use object_store::ObjectStoreExt;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 签名 URL 的有效期只覆盖发起 PUT：S3 在请求到达时核对签名，传输本身不受它约束。
pub(crate) const DIRECT_URL_TTL: Duration = Duration::from_secs(600);
const MAX_COMPLETED_CLAIMS: usize = 16_384;
/// 暂存对象落在 `<prefix>/_staging/` 下；page 段是十六进制 token，不会与它同名。
pub(crate) const STAGING_SEGMENT: &str = "_staging";
/// 与 `Multipart::next_part` 和服务端中转上传相同，按内容前 8 KiB 判定类型。
const SNIFF_BYTES: u64 = 8 * 1024;
/// 存储按 PUT 的类型回放对象：固定为 octet-stream，浏览器申报的 `text/html` 与 SVG 进不了存储域。
pub(crate) const DIRECT_CONTENT_TYPE: &str = "application/octet-stream";

/// 浏览器 PUT 时必须原样带上 `content_type`，它签进了 URL。
#[derive(Debug, Serialize)]
pub(crate) struct DirectGrant {
    pub(crate) url: String,
    pub(crate) content_type: &'static str,
    pub(crate) token: String,
}

/// 页面凭据与字段的 `direct()` 声明已由 host 校验过的一次直传申请。
pub(crate) struct DirectRequest<'a> {
    pub(crate) page: &'a str,
    pub(crate) field: &'a str,
    pub(crate) name: &'a str,
    pub(crate) size: u64,
    pub(crate) viewer: &'a Viewer,
}

impl ObjectStoreUploads {
    pub(crate) fn direct_max_bytes(&self) -> u64 {
        self.direct_max_bytes
    }

    /// 暂存 key 由本机生成，字节数记进授权 token，回报时按复制后的最终对象核对。
    pub(crate) async fn grant(&self, request: &DirectRequest<'_>) -> LiveResult<DirectGrant> {
        if request.size == 0 || request.size > self.direct_max_bytes {
            return Err(LiveError::invalid("direct upload size is out of range"));
        }
        let Some(signer) = &self.signer else {
            return Err(LiveError::internal("this object store cannot sign URLs"));
        };
        let path = self.staging().join(sanitize(request.page)).join(format!(
            "{}-{}",
            kxed_utils::id::next_id(),
            sanitize(request.name)
        ));
        let options = SignedUrlOptions::default()
            .with_signed_header(CONTENT_TYPE, HeaderValue::from_static(DIRECT_CONTENT_TYPE));
        let url = self
            .bounded(signer.signed_url_opts(Method::PUT, &path, DIRECT_URL_TTL, &options))
            .await?;
        let reference = format!("{}/{}", path.as_ref(), request.size);
        Ok(DirectGrant {
            url: url.to_string(),
            content_type: DIRECT_CONTENT_TYPE,
            token: self.token_key.sign_scoped(
                &reference,
                &[request.page, request.field],
                request.viewer,
            ),
        })
    }

    /// 授权 token 不是本 key 为这个 page、字段与身份签发的，或暂存对象不在、已被消费，一律 404。
    /// 复制前先 head 暂存对象拦截超限或体积不符，复制后立即删除暂存并登记消费，防止并发二次回报复制。
    pub(crate) async fn complete(
        &self,
        token: &str,
        page: &str,
        field: &str,
        name: &str,
        viewer: &Viewer,
    ) -> LiveResult<UploadedFile> {
        let not_found = || LiveError::not_found("upload not found");
        let reference = self
            .token_key
            .open_scoped(token, &[page, field], viewer)
            .ok_or_else(not_found)?;
        let (key, size) = reference.rsplit_once('/').ok_or_else(not_found)?;
        let size: u64 = size.parse().map_err(|_| not_found())?;
        if size == 0 || size > self.direct_max_bytes {
            return Err(LiveError::invalid(
                "uploaded object does not match the granted size",
            ));
        }
        let staged = Path::parse(key).map_err(|_| not_found())?;
        staged
            .prefix_match(&self.staging())
            .and_then(|mut rest| rest.next())
            .ok_or_else(not_found)?;
        let claim = self.claims.claim(staged.as_ref()).ok_or_else(not_found)?;
        let staged_meta = self.bounded(self.store.head(&staged)).await?;
        if staged_meta.size != size || staged_meta.size > self.direct_max_bytes {
            self.forget(&staged).await;
            claim.finish();
            return Err(LiveError::invalid(
                "uploaded object does not match the granted size",
            ));
        }
        let path = self.key(page, name);
        let (store, from, to) = (self.store.clone(), staged.clone(), path.clone());
        let copy = async move { store.copy(&from, &to).await };
        if let Err(error) = self.write(&path, Box::pin(copy)).await {
            if mirror_failed(&error) {
                self.forget(&path).await;
                self.forget(&staged).await;
                claim.finish();
            }
            return Err(error);
        }
        let _ = self.bounded(self.store.delete(&staged)).await;
        claim.finish();
        let committed = self.inspect(&path, size, name, viewer).await;
        if committed.is_err() {
            self.forget(&path).await;
        }
        committed
    }

    /// 暂存对象已删，失败时浏览器无从重新回报，调用方删掉最终对象。
    async fn inspect(
        &self,
        path: &Path,
        size: u64,
        name: &str,
        viewer: &Viewer,
    ) -> LiveResult<UploadedFile> {
        let stored = self.bounded(self.store.head(path)).await?;
        if stored.size != size || stored.size > self.direct_max_bytes {
            return Err(LiveError::invalid(
                "uploaded object does not match the granted size",
            ));
        }
        let head = self
            .bounded(self.store.get_range(path, 0..size.min(SNIFF_BYTES)))
            .await?;
        let content_type = kxed_core::detect_mime(&head).to_owned();
        Ok(UploadedFile {
            token: self
                .token_key
                .sign_file(path.as_ref(), size, &content_type, viewer),
            name: name.to_string(),
            content_type,
            size,
        })
    }

    fn staging(&self) -> Path {
        self.prefix.clone().join(STAGING_SEGMENT)
    }
}

#[derive(Clone, Copy)]
enum ClaimState {
    InFlight,
    Completed(Instant),
}

/// 同一暂存 key 在并发或 URL 有效期内只允许完成一次，阻止重放 `grant.token` 复制多份最终对象。
#[derive(Clone, Default)]
pub(crate) struct DirectClaims(Arc<Mutex<HashMap<String, ClaimState>>>);

pub(crate) struct ClaimGuard {
    claims: Arc<Mutex<HashMap<String, ClaimState>>>,
    key: Option<String>,
}

impl DirectClaims {
    fn claim(&self, key: &str) -> Option<ClaimGuard> {
        let mut map = self.0.lock().expect("direct upload claims");
        let now = Instant::now();
        let ttl = DIRECT_URL_TTL.saturating_mul(2);
        map.retain(|_, state| match state {
            ClaimState::InFlight => true,
            ClaimState::Completed(at) => now.saturating_duration_since(*at) < ttl,
        });
        if map.contains_key(key) {
            return None;
        }
        if map.len() >= MAX_COMPLETED_CLAIMS {
            let oldest = map
                .iter()
                .filter_map(|(k, state)| match state {
                    ClaimState::Completed(at) => Some((k.clone(), *at)),
                    ClaimState::InFlight => None,
                })
                .min_by_key(|(_, at)| *at)
                .map(|(k, _)| k);
            if let Some(oldest) = oldest {
                map.remove(&oldest);
            }
        }
        map.insert(key.to_owned(), ClaimState::InFlight);
        Some(ClaimGuard {
            claims: self.0.clone(),
            key: Some(key.to_owned()),
        })
    }
}

impl ClaimGuard {
    fn finish(mut self) {
        if let Some(key) = self.key.take() {
            self.claims
                .lock()
                .expect("direct upload claims")
                .insert(key, ClaimState::Completed(Instant::now()));
        }
    }
}

impl Drop for ClaimGuard {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            self.claims
                .lock()
                .expect("direct upload claims")
                .remove(&key);
        }
    }
}
