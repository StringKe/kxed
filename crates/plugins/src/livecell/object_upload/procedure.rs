//! procedure input 里的 `UploadRef` 与 `upload.begin` 共用同一份对象存储与签名密钥：Livecell 页面、`/_rpc` 与 Tauri 上传的文件按同一规则签发与核对，令牌只对签发时同一 guard 与租户的调用方有效。

use super::direct::{DIRECT_CONTENT_TYPE, DIRECT_URL_TTL};
use super::{sanitize, ObjectStoreUploads, DIRECT_MAX_BYTES_LIMIT};
use crate::object_store::ObjectStoreError;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, Method};
use kxed_core::{AppErr, Identity, StatusCode};
use kxed_livecell::Viewer;
use kxed_runtime::procedure::{Begin, UploadService, UploadTicket};
use object_store::signer::SignedUrlOptions;

/// `/_rpc` 上传落在 `<prefix>/_rpc/` 下，与页面上传的 page 段分开。
const RPC_SEGMENT: &str = "_rpc";

fn viewer_of(who: &Identity) -> Viewer {
    let viewer = Viewer::authenticated(who.subject()).with_guard(who.guard().as_str());
    match who.tenant() {
        Some(tenant) => viewer.with_tenant(tenant),
        None => viewer,
    }
}

impl UploadService for ObjectStoreUploads {
    fn accepts(&self, token: &str, who: &Identity) -> bool {
        ObjectStoreUploads::accepts(self, token, &viewer_of(who))
    }

    /// 签发直传 PUT 地址：大小不超过 `livecell.uploads.direct_max_bytes`，PUT 时必须带签进 URL 的 `content-type`。
    fn begin<'a>(&'a self, who: &'a Identity, name: &'a str, size: u64) -> Begin<'a> {
        Box::pin(async move {
            let max_bytes = self.direct_max_bytes.min(DIRECT_MAX_BYTES_LIMIT);
            if size == 0 || size > max_bytes || !valid_name(name) {
                return Err(AppErr::bad_request("upload size or name is invalid")
                    .with_code("rpc_upload_rejected"));
            }
            let path = self.prefix.clone().join(RPC_SEGMENT).join(format!(
                "{}-{}",
                kxed_utils::id::next_id(),
                sanitize(name)
            ));
            let options = SignedUrlOptions::default()
                .with_signed_header(CONTENT_TYPE, HeaderValue::from_static(DIRECT_CONTENT_TYPE));
            let url = self
                .client
                .signed_url_opts(Method::PUT, &path, DIRECT_URL_TTL, &options)
                .await
                .map_err(|error| match error {
                    ObjectStoreError::Unsigned => AppErr::new(
                        StatusCode::NOT_IMPLEMENTED,
                        "this object store cannot sign upload URLs",
                    )
                    .with_code("rpc_upload_unsupported"),
                    other => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
                })?;
            Ok(UploadTicket {
                url: url.to_string(),
                token: self.token_key.sign(path.as_ref(), &viewer_of(who)),
            })
        })
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 1024 && !name.bytes().any(|byte| byte.is_ascii_control())
}
