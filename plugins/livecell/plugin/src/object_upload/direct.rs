//! `FileUpload::direct()` 的浏览器直传：字节从浏览器直接 PUT 进暂存前缀，不经过本进程。
//! 签名 PUT 限制不了长度、有效期内可以反复写，所以暂存对象不进任何字段：回报时先复制到
//! 服务端新生成的最终 key，再按最终对象核对大小与上限，浏览器之后改不到它。

use super::{mirror_failed, sanitize, ObjectStoreUploads};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, Method};
use kxed_livecell::{LiveError, LiveResult, UploadedFile, Viewer};
use object_store::path::Path;
use object_store::signer::SignedUrlOptions;
use object_store::ObjectStoreExt;
use serde::Serialize;
use std::time::Duration;

/// 签名 URL 的有效期只覆盖发起 PUT：S3 在请求到达时核对签名，传输本身不受它约束。
pub(crate) const DIRECT_URL_TTL: Duration = Duration::from_secs(600);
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
            uuid::Uuid::new_v4(),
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

    /// 授权 token 不是本 key 为这个 page、字段与租户签发的，或暂存对象不在，一律 404。
    /// 暂存对象复制到新的最终 key 后删除；最终对象的大小与授权不符或超过当前上限时删掉并拒绝。
    /// 复制到镜像失败是终局的 500，浏览器不会再回报，暂存与最终对象都删掉。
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
        let staged = Path::parse(key).map_err(|_| not_found())?;
        staged
            .prefix_match(&self.staging())
            .and_then(|mut rest| rest.next())
            .ok_or_else(not_found)?;
        let path = self.key(page, name);
        let (store, from, to) = (self.store.clone(), staged.clone(), path.clone());
        let copy = async move { store.copy(&from, &to).await };
        if let Err(error) = self.write(&path, Box::pin(copy)).await {
            if mirror_failed(&error) {
                self.forget(&path).await;
                self.forget(&staged).await;
            }
            return Err(error);
        }
        let _ = self.bounded(self.store.delete(&staged)).await;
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
        Ok(UploadedFile {
            token: self.token_key.sign(path.as_ref(), viewer),
            name: name.to_string(),
            content_type: kxed_core::detect_mime(&head).to_owned(),
            size,
        })
    }

    fn staging(&self) -> Path {
        self.prefix.clone().join(STAGING_SEGMENT)
    }
}
