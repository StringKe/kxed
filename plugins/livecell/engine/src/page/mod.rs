use crate::asset::{AssetDirError, AssetOverrideReport, AssetPublishReport};
use crate::{Assets, Document, HeadTag, Html, HtmlHtml, MountedPage, Script, Slot, Style};
use std::path::Path;
use std::sync::Arc;

pub const ALPINE_VERSION: &str = "3.17.4";
pub const ASSET_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-p1");
pub const STYLE_CSS: &str = concat!(
    include_str!("../../assets/tokens.css"),
    include_str!("../../assets/motion.css"),
    include_str!("../../assets/livecell.css"),
    include_str!("../../assets/components.css"),
    include_str!("../../assets/buttons.css"),
    include_str!("../../assets/collections.css"),
    include_str!("../../assets/tables.css"),
    include_str!("../../assets/infolist.css"),
    include_str!("../../assets/widget.css"),
    include_str!("../../assets/uploads.css"),
    include_str!("../../assets/actions.css"),
    include_str!("../../assets/notification.css"),
    include_str!("../../assets/color.css"),
    include_str!("../../assets/layout.css"),
    include_str!("../../assets/slots.css"),
    include_str!("../../assets/table-tools.css")
);
pub const RUNTIME_JS: &str = include_str!("../../assets/runtime.js");
/// 页面能工作所需的最小 Content-Security-Policy。Alpine CSP 构建不求值字符串，脚本全部同源加载；
/// `style-src` 仍需 `'unsafe-inline'`：style 属性里的动态 CSS 变量、morph 同步 style 属性与 Trix
/// 注入的 `<style>` 都受它约束。`connect-src 'self'` 按 CSP3 覆盖同源的 ws 与 wss；`form-action` 不回落 `default-src`，需单独收窄。
pub const REQUIRED_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

type HtmlTransform = Arc<dyn Fn(&mut HtmlHtml) + Send + Sync>;
type HeadTransform = Arc<dyn Fn(&mut Vec<HeadTag>) + Send + Sync>;
type BodyTransform = Arc<dyn Fn(&mut Vec<Slot>) + Send + Sync>;
type DocumentTransform = Arc<dyn Fn(&mut Document) + Send + Sync>;

#[derive(Clone)]
pub struct Layout {
    endpoint: String,
    assets: Assets,
    asset_base_url: Option<String>,
    html_transforms: Vec<HtmlTransform>,
    head_transforms: Vec<HeadTransform>,
    body_transforms: Vec<BodyTransform>,
    document_transforms: Vec<DocumentTransform>,
    expired_notice: Option<ExpiredNotice>,
}

#[derive(Clone)]
struct ExpiredNotice {
    title: String,
    message: String,
    action: String,
}

impl Layout {
    pub fn new() -> Self {
        Self::for_endpoint("/_livecell")
    }

    pub fn for_endpoint(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            assets: Assets::livecell(),
            asset_base_url: None,
            html_transforms: Vec::new(),
            head_transforms: Vec::new(),
            body_transforms: Vec::new(),
            document_transforms: Vec::new(),
            expired_notice: None,
        }
    }

    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    pub fn styles(mut self, styles: impl IntoIterator<Item = Style>) -> Self {
        self.assets = std::mem::take(&mut self.assets).styles(styles);
        self
    }

    pub fn scripts(mut self, scripts: impl IntoIterator<Item = Script>) -> Self {
        self.assets = std::mem::take(&mut self.assets).scripts(scripts);
        self
    }

    /// head 里的 `<link>` 与 `<script>` 改指这个前缀，形如 `<prefix>/<hash>/<public path>`，
    /// 与 `publish_assets_to` 写出的目录逐段对应。只作用于 Layout 自己注册并导出的资产，
    /// 组件在渲染期带进来的那些继续走 `/_livecell/assets/` fallback 路由，否则会 404。
    pub fn asset_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.asset_base_url = Some(base_url.into());
        self
    }

    /// 用本地目录里的同名文件覆盖已注册资产，命中的那一份重算 content hash。
    /// 只在启动时读一次，页面里的 hash 与后续资产请求因此同源，改了文件要重启进程。
    /// N>1 下这个目录必须全集群一致，否则同一个 URL 会在不同进程返回不同内容。
    pub fn override_assets_from(
        &mut self,
        dir: &Path,
    ) -> Result<AssetOverrideReport, AssetDirError> {
        self.assets.override_from_dir(dir)
    }

    /// 把当前生效的资产导出到目录，必须在 `override_assets_from` 之后调用。
    pub fn publish_assets_to(&self, dir: &Path) -> Result<AssetPublishReport, AssetDirError> {
        self.assets.publish_to_dir(dir)
    }

    /// 覆盖 page 失效后浏览器内置提示的标题、说明与重新加载按钮文案。
    pub fn expired_notice(
        mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        action: impl Into<String>,
    ) -> Self {
        self.expired_notice = Some(ExpiredNotice {
            title: title.into(),
            message: message.into(),
            action: action.into(),
        });
        self
    }

    pub fn with_html<F>(mut self, transform: F) -> Self
    where
        F: Fn(&mut HtmlHtml) + Send + Sync + 'static,
    {
        self.html_transforms.push(Arc::new(transform));
        self
    }

    pub fn with_head<F>(mut self, transform: F) -> Self
    where
        F: Fn(&mut Vec<HeadTag>) + Send + Sync + 'static,
    {
        self.head_transforms.push(Arc::new(transform));
        self
    }

    pub fn with_body<F>(mut self, transform: F) -> Self
    where
        F: Fn(&mut Vec<Slot>) + Send + Sync + 'static,
    {
        self.body_transforms.push(Arc::new(transform));
        self
    }

    pub fn with_document<F>(mut self, transform: F) -> Self
    where
        F: Fn(&mut Document) + Send + Sync + 'static,
    {
        self.document_transforms.push(Arc::new(transform));
        self
    }

    pub fn document(&self, title: impl Into<String>, mounted: &MountedPage) -> Document {
        let mut main = Slot::new("main", "main", mounted.html.clone())
            .attribute("data-livecell-page", &mounted.page)
            .attribute("data-livecell-connection", &mounted.connection)
            .attribute("data-livecell-csrf", &mounted.csrf)
            .attribute("data-livecell-revision", mounted.revision.to_string())
            .attribute("data-livecell-endpoint", &self.endpoint);
        if let Some(guard) = &mounted.guard {
            main = main.attribute("data-livecell-guard", guard);
        }
        if let Some(notice) = &self.expired_notice {
            main = main
                .attribute("data-livecell-expired-title", &notice.title)
                .attribute("data-livecell-expired-message", &notice.message)
                .attribute("data-livecell-expired-action", &notice.action);
        }
        let notifications = Slot::new("notifications", "div", Html::default())
            .attribute("id", "lc-livecell-notifications")
            .attribute("data-livecell-id", "livecell-notifications")
            .attribute("aria-live", "polite");
        // Layout 的 with_html 在其后执行，显式改写 lang 时以它为准。
        let mut html = HtmlHtml::new();
        html.attributes_mut().set_lang(mounted.locale.as_str());
        let mut document = Document {
            html,
            title: title.into(),
            head: {
                let mut tags = vec![
                    HeadTag::charset("utf-8"),
                    HeadTag::meta_name("viewport", "width=device-width,initial-scale=1"),
                ];
                let exported = self.assets.source_keys();
                let mut assets = self.assets.clone();
                assets.extend(&mounted.assets);
                tags.extend(assets.head_tags_with_base(&crate::asset::HeadUrls {
                    endpoint: &self.endpoint,
                    base_url: self.asset_base_url.as_deref(),
                    exported: &exported,
                }));
                tags
            },
            body_attributes: Default::default(),
            body: vec![main, notifications],
        };
        for transform in &self.html_transforms {
            transform(&mut document.html);
        }
        for transform in &self.head_transforms {
            transform(&mut document.head);
        }
        for transform in &self.body_transforms {
            transform(&mut document.body);
        }
        for transform in &self.document_transforms {
            transform(&mut document);
        }
        document
    }

    pub fn file(&self, logical_path: &str) -> Option<&'static str> {
        self.assets.file(logical_path)
    }
}

impl Default for Layout {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
