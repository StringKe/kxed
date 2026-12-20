//! 正文图片的 builder。图片走与 FileUpload 相同的上传端点，文档里只存 token。

use super::RichText;
use crate::sdui::fields::file_upload::IntoAccept;
use crate::sdui::schema::{Closure, IntoClosure};
use crate::sdui::Viewer;
use std::sync::Arc;

impl RichText {
    /// 图片显示地址模板，必须恰好含一个 `{token}`，且是相对地址或 `http`、`https` 地址；不合规时按没声明处理。
    /// 声明它，工具里的 `RichTextTool::Image` 才生效。模板变化时浏览器会重建编辑器并清空撤销记录，不要写入随渲染变化的内容。
    pub fn image_url(mut self, template: impl IntoClosure<String>) -> Self {
        self.policy.image_url = Some(template.into_closure());
        self.sync_rule()
    }

    /// 允许的图片类型，写法同 `FileUpload::accept`，默认 `DEFAULT_IMAGE_MIME_TYPES`。
    pub fn image_accept(mut self, accept: impl IntoAccept) -> Self {
        self.policy.limits.accept = Some(accept.into_accept());
        self.sync_rule()
    }

    /// 单张图片的体积上限，单位字节，前后端双端校验。
    pub fn image_max_size_bytes(mut self, bytes: impl IntoClosure<usize>) -> Self {
        let bytes = bytes.into_closure();
        self.policy.limits.max_bytes = Some(Closure::new(move |ctx| bytes.get(ctx) as u64));
        self.sync_rule()
    }

    /// 附带服务端可信上传上下文键值，语义同 `FileUpload::upload_context`。
    pub fn image_upload_context(
        mut self,
        key: impl IntoClosure<String>,
        value: impl IntoClosure<String>,
    ) -> Self {
        self.image_context
            .push((key.into_closure(), value.into_closure()));
        self
    }

    /// 图片 token 的签名校验，语义同 `FileUpload::verify_token`。没有它也没有声明 `image_unverified_tokens` 时，带图片的正文一律被拒。
    pub fn image_verify_token(
        mut self,
        verify: impl Fn(&str, &Viewer) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.policy.limits.verify = Some(Arc::new(verify));
        self.sync_rule()
    }

    /// 接受只过形状检查的图片 token，语义同 `FileUpload::unverified_tokens`。
    pub fn image_unverified_tokens(mut self) -> Self {
        self.policy.limits.unverified = true;
        self.sync_rule()
    }
}
