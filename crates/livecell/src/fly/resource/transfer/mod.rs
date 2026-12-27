//! host adapter 用的导出与导入管线：`Panel::register` 把带 `ExportAction` 或 `ImportAction` 的 Resource 交到这里，host 在 `collect` 的作用域里调用注册回调，取回这些路由并挂到 `{list}/export` 与 `{list}/import`。
//! 页面权限、Panel 准入与租户核对都在 Fly 一侧完成，host 只做 HTTP、取身份与读请求体。

mod document;
mod export;
mod format;
#[cfg(feature = "fuzz")]
pub mod fuzz_entry;
mod import;
mod import_fields;
#[cfg(test)]
mod import_fields_tests;
#[cfg(test)]
mod import_tests;
mod receipt;
mod resource;
pub mod sheet;
#[cfg(test)]
mod tests;

pub use export::CsvDownload;
pub(crate) use export::MAX_EXPORT_ROWS;
pub use format::{
    CsvExportFormat, CsvImportFormat, ExportColumn, ExportFormat, ExportSession,
    ExportSheetPayload, ImportErrorRow, ImportFormat, TemplateColumn, TransferDownload,
    TransferFormats,
};
pub(crate) use resource::{PanelGate, ResourceTransfer};

use crate::sdui::{ComponentFuture, HeadTag, Language, Viewer};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 一次 HTTP 请求交给 Fly 的事实：可信 viewer、按 pattern 解码后的路由参数、原始查询串、协商出的界面语言，以及导入表单要带上的 session CSRF 令牌（host 在 POST 时自己核对）。
pub struct TransferRequest {
    pub viewer: Viewer,
    pub params: BTreeMap<String, String>,
    pub query: Option<String>,
    pub language: Language,
    pub csrf: String,
}

/// 失败时整页呈现的结果：HTTP 状态码与已渲染的结果页。
pub struct TransferFailure {
    pub status: u16,
    pub document: String,
}

pub(crate) trait Transfer: Send + Sync {
    fn export(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, Result<CsvDownload, TransferFailure>>;
    fn export_formatted(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, Result<TransferDownload, TransferFailure>>;
    fn import_page(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, Result<String, TransferFailure>>;
    fn import(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
        filename: Option<String>,
        bytes: Vec<u8>,
    ) -> ComponentFuture<'_, Result<String, TransferFailure>>;
    fn import_too_large(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, TransferFailure>;
    fn import_template(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, Result<TransferDownload, TransferFailure>>;
    fn import_error_receipt(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
        format_id: String,
        payload: String,
    ) -> ComponentFuture<'_, Result<TransferDownload, TransferFailure>>;
}

/// host 交来的文档装配上下文：优先使用完整 `Layout` 走 `Layout::static_document`，兼容旧 `with_head` 传入的 head 标签。
#[derive(Clone)]
pub(crate) struct Head {
    pub layout: Option<crate::Layout>,
    pub tags: Arc<[HeadTag]>,
}

impl Default for Head {
    fn default() -> Self {
        Self {
            layout: None,
            tags: Arc::from([]),
        }
    }
}

/// 一个 Resource 的导出与导入路由，`list_pattern` 是列表页的路由 pattern（例如 `/t/{tenant}/orders`）。
#[derive(Clone)]
pub struct TransferRoute {
    list: String,
    export: bool,
    import: bool,
    handler: Arc<dyn Transfer>,
    head: Head,
    formats: TransferFormats,
}

impl TransferRoute {
    pub(crate) fn new(
        list: String,
        export: bool,
        import: bool,
        handler: Arc<dyn Transfer>,
    ) -> Self {
        Self {
            list,
            export,
            import,
            handler,
            head: Head::default(),
            formats: TransferFormats::csv_only(),
        }
    }

    /// 注入宿主 `Layout`，使导入页、导入结果页与失败页全部经 `Layout::static_document` 共享 `title_suffix`、`favicon`、`PageHead`、`STYLE_CSS` 与脚本管线。
    pub fn with_layout(mut self, layout: crate::Layout) -> Self {
        self.head.layout = Some(layout);
        self
    }

    /// 导入页 Panel 外壳的 head 元素，host 传入 Livecell Layout 的 `head_tags()`；其中的脚本按原顺序外链，没有页面连接时只注册外壳用到的 Alpine 组件。
    /// 不传时外壳没有交互（账户菜单、侧栏折叠与配色切换不可用）。
    pub fn with_head(mut self, head: Vec<HeadTag>) -> Self {
        self.head.tags = head.into();
        self
    }

    /// 注入可插拔的导出与导入格式表（默认仅含内置 CSV）。
    pub fn with_formats(mut self, formats: TransferFormats) -> Self {
        self.formats = formats;
        self
    }

    pub fn formats(&self) -> &TransferFormats {
        &self.formats
    }

    pub fn list_pattern(&self) -> &str {
        &self.list
    }

    pub fn export_pattern(&self) -> Option<String> {
        self.export
            .then(|| sub_path(&self.list, crate::fly::resource::routes::EXPORT_SEGMENT))
    }

    pub fn import_pattern(&self) -> Option<String> {
        self.import
            .then(|| sub_path(&self.list, crate::fly::resource::routes::IMPORT_SEGMENT))
    }

    pub fn import_template_pattern(&self) -> Option<String> {
        self.import_pattern()
            .map(|import| format!("{import}/template"))
    }

    pub fn import_errors_pattern(&self) -> Option<String> {
        self.import_pattern()
            .map(|import| format!("{import}/errors"))
    }

    pub async fn export(&self, request: TransferRequest) -> Result<CsvDownload, TransferFailure> {
        self.handler
            .export(request, self.head.clone(), self.formats.clone())
            .await
    }

    pub async fn export_formatted(
        &self,
        request: TransferRequest,
    ) -> Result<TransferDownload, TransferFailure> {
        self.handler
            .export_formatted(request, self.head.clone(), self.formats.clone())
            .await
    }

    pub async fn import_page(&self, request: TransferRequest) -> Result<String, TransferFailure> {
        self.handler
            .import_page(request, self.head.clone(), self.formats.clone())
            .await
    }

    pub async fn import(
        &self,
        request: TransferRequest,
        bytes: Vec<u8>,
    ) -> Result<String, TransferFailure> {
        self.import_with_filename(request, None, bytes).await
    }

    pub async fn import_with_filename(
        &self,
        request: TransferRequest,
        filename: Option<String>,
        bytes: Vec<u8>,
    ) -> Result<String, TransferFailure> {
        self.handler
            .import(
                request,
                self.head.clone(),
                self.formats.clone(),
                filename,
                bytes,
            )
            .await
    }

    /// 导入请求体超过 host 的请求体上限、文件没有读完时的结果页，状态码 413。
    /// 准入与权限照常核对；被拒时是对应的拒绝结果页。
    pub async fn import_too_large(&self, request: TransferRequest) -> TransferFailure {
        self.handler
            .import_too_large(request, self.head.clone(), self.formats.clone())
            .await
    }

    /// 按 `?format=` 生成标准导入模板下载（默认 CSV）。
    pub async fn import_template(
        &self,
        request: TransferRequest,
    ) -> Result<TransferDownload, TransferFailure> {
        self.handler
            .import_template(request, self.head.clone(), self.formats.clone())
            .await
    }

    /// 按指定格式生成失败行错误回执下载。
    pub async fn import_error_receipt(
        &self,
        request: TransferRequest,
        format_id: String,
        payload: String,
    ) -> Result<TransferDownload, TransferFailure> {
        self.handler
            .import_error_receipt(
                request,
                self.head.clone(),
                self.formats.clone(),
                format_id,
                payload,
            )
            .await
    }
}

fn sub_path(list: &str, segment: &str) -> String {
    format!("{}/{segment}", list.trim_end_matches('/'))
}

thread_local! {
    static OFFERED: RefCell<Option<Vec<TransferRoute>>> = const { RefCell::new(None) };
}

/// 在 `register` 期间同步收集 `Panel::register` 交出的路由；作用域之外注册的 Panel 没有 host 路由。
pub fn collect<T>(register: impl FnOnce() -> T) -> (T, Vec<TransferRoute>) {
    let outer = OFFERED.with(|offered| offered.borrow_mut().replace(Vec::new()));
    let result = register();
    let routes = OFFERED.with(|offered| std::mem::replace(&mut *offered.borrow_mut(), outer));
    (result, routes.unwrap_or_default())
}

/// 没有 host 在收集时返回 false，Panel 据此告警：页头的导出与导入会落到 404。
pub(crate) fn offer(route: TransferRoute) -> bool {
    OFFERED.with(|offered| match offered.borrow_mut().as_mut() {
        Some(routes) => {
            routes.push(route);
            true
        }
        None => false,
    })
}
