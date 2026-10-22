//! `FileUpload::direct()` 的浏览器直传：字节从浏览器直接 PUT 进对象存储，不经过本进程。
//! 授权 token 的 MAC 绑定 page、字段、租户、服务端生成的对象 key 与申报的字节数；
//! 浏览器传完回报这个 token，核对对象确实存在且大小一致后才换成普通上传 token 写进字段。

use super::ObjectStoreUploads;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, Method};
use kxed_livecell::{LiveError, LiveResult, UploadedFile, Viewer};
use object_store::signer::SignedUrlOptions;
use object_store::ObjectStoreExt;
use serde::Serialize;
use std::time::Duration;

/// 签名 URL 的有效期只覆盖发起 PUT：S3 在请求到达时核对签名，传输本身不受它约束。
pub(crate) const DIRECT_URL_TTL: Duration = Duration::from_secs(600);
/// 与 `Multipart::next_part` 和服务端中转上传相同，按内容前 8 KiB 判定类型。
const SNIFF_BYTES: u64 = 8 * 1024;
const FALLBACK_TYPE: &str = "application/octet-stream";

/// 浏览器 PUT 时必须原样带上 `content_type`，它与字节数一起签进了 URL。
#[derive(Debug, Serialize)]
pub(crate) struct DirectGrant {
    pub(crate) url: String,
    pub(crate) content_type: String,
    pub(crate) token: String,
}

/// 页面凭据已由 host 校验过的一次直传申请。
pub(crate) struct DirectRequest<'a> {
    pub(crate) page: &'a str,
    pub(crate) field: &'a str,
    pub(crate) name: &'a str,
    pub(crate) content_type: &'a str,
    pub(crate) size: u64,
    pub(crate) viewer: &'a Viewer,
}

impl ObjectStoreUploads {
    pub(crate) fn direct_max_bytes(&self) -> u64 {
        self.direct_max_bytes
    }

    /// key 由本机生成，`Content-Type` 签进 URL。预签名 PUT 限制不了请求体长度（签名器不接受签
    /// `Content-Length`），字节数记进授权 token，回报时按存储里的实际大小核对。
    pub(crate) async fn grant(&self, request: &DirectRequest<'_>) -> LiveResult<DirectGrant> {
        if request.size == 0 || request.size > self.direct_max_bytes {
            return Err(LiveError::invalid("direct upload size is out of range"));
        }
        let Some(signer) = &self.signer else {
            return Err(LiveError::internal("this object store cannot sign URLs"));
        };
        let path = self.key(request.page, request.name);
        let content_type = media_type(request.content_type);
        let options = SignedUrlOptions::default().with_signed_header(
            CONTENT_TYPE,
            HeaderValue::from_str(content_type).map_err(LiveError::internal)?,
        );
        let url = self
            .bounded(signer.signed_url_opts(Method::PUT, &path, DIRECT_URL_TTL, &options))
            .await?;
        let reference = format!("{}/{}", path.as_ref(), request.size);
        Ok(DirectGrant {
            url: url.to_string(),
            content_type: content_type.to_string(),
            token: self.token_key.sign_scoped(
                &reference,
                &[request.page, request.field],
                request.viewer,
            ),
        })
    }

    /// 授权 token 不是本 key 为这个 page、字段与租户签发的一律 404；对象大小与授权不符时删掉对象并拒绝。
    /// 返回的描述符与中转上传同形：token 绑定租户，类型按对象前 8 KiB 判定。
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
        let path = self.contained(key).ok_or_else(not_found)?;
        let stored = self.bounded(self.store.head(&path)).await?;
        if stored.size != size {
            let _ = self.bounded(self.store.delete(&path)).await;
            return Err(LiveError::invalid(
                "uploaded object does not match the granted size",
            ));
        }
        let head = self
            .bounded(self.store.get_range(&path, 0..size.min(SNIFF_BYTES)))
            .await?;
        Ok(UploadedFile {
            token: self.token_key.sign(path.as_ref(), viewer),
            name: name.to_string(),
            content_type: kxed_core::detect_mime(&head).to_owned(),
            size,
        })
    }
}

/// 只保留 `type/subtype` 且两段都是 RFC 9110 token 字符，参数与不合形状的申报一律换成 octet-stream。
fn media_type(declared: &str) -> &str {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
    };
    match declared.split_once('/') {
        Some((kind, subtype)) if declared.len() <= 127 && token(kind) && token(subtype) => declared,
        _ => FALLBACK_TYPE,
    }
}

#[cfg(test)]
mod tests {
    use super::media_type;

    #[test]
    fn declared_types_keep_only_a_bare_media_type() {
        assert_eq!(media_type("application/pdf"), "application/pdf");
        assert_eq!(media_type("image/svg+xml"), "image/svg+xml");
        for declared in [
            "",
            "pdf",
            "text/html; charset=utf-8",
            "a/b/c",
            "/x",
            "x/",
            "text/ht\nml",
        ] {
            assert_eq!(
                media_type(declared),
                "application/octet-stream",
                "{declared:?}"
            );
        }
    }
}
