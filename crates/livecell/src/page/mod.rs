use crate::asset::{AssetDirError, AssetOverrideReport, AssetPublishReport};
use crate::{Assets, Document, HeadTag, RenderHookRegistry, Script, Slot, Style};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

mod document;
mod notices;
mod static_doc;
mod theme;

pub use document::{CommandTransport, PushTransport};
pub use notices::NoticeCopy;
pub use static_doc::StaticDocumentOptions;
#[allow(unused_imports)]
pub use theme::{PanelTheme, Radius, ThemePreference};

pub const ALPINE_VERSION: &str = "3.17.5";
pub const ASSET_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-p1");
pub const STYLE_CSS: &str = concat!(
    include_str!("../../assets/tokens.css"),
    include_str!("../../assets/motion.css"),
    include_str!("../../assets/route-skeleton.css"),
    include_str!("../../assets/livecell.css"),
    include_str!("../../assets/components.css"),
    include_str!("../../assets/surface.css"),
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
    include_str!("../../assets/table-tools.css"),
    include_str!("../../assets/fly-table-ux.css"),
    include_str!("../../assets/fly-enhancements.css"),
    include_str!("../../assets/fly-polish.css")
);
pub const RUNTIME_JS: &str = include_str!("../../assets/runtime.js");
/// 框架内置默认 SVG 站点图标，通过 `{endpoint}/favicon.svg` 同源下发并自动注入所有文档 `<head>`。
pub const FAVICON_SVG: &str = include_str!("../../assets/favicon.svg");
/// 页面能工作所需的最小 Content-Security-Policy。Alpine CSP 构建不求值字符串，脚本全部同源加载。
/// `style-src` 仍需 `'unsafe-inline'`：style 属性里的动态 CSS 变量、morph 同步 style 属性与 Trix 注入的 `<style>` 都受它约束。
/// `connect-src 'self'` 按 CSP3 覆盖同源的 ws 与 wss；`form-action` 不回落 `default-src`，需单独收窄。
pub const REQUIRED_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

type HtmlTransform = Arc<dyn Fn(&mut BTreeMap<String, String>) + Send + Sync>;
type HeadTransform = Arc<dyn Fn(&mut Vec<HeadTag>) + Send + Sync>;
type BodyTransform = Arc<dyn Fn(&mut Vec<Slot>) + Send + Sync>;
type DocumentTransform = Arc<dyn Fn(&mut Document) + Send + Sync>;

/// `page::Layout` 的无冲突别名，与 `fly::panel::PanelShellLayout` 区分文档壳与后台导航布局。
#[allow(dead_code)]
pub type DocumentLayout = Layout;

#[derive(Clone)]
pub struct Layout {
    endpoint: String,
    base_path: Option<String>,
    command_transport: CommandTransport,
    push_transport: PushTransport,
    favicon: Option<String>,
    title_suffix: Option<String>,
    theme: Option<PanelTheme>,
    assets: Assets,
    asset_base_url: Option<String>,
    html_transforms: Vec<HtmlTransform>,
    head_transforms: Vec<HeadTransform>,
    body_transforms: Vec<BodyTransform>,
    document_transforms: Vec<DocumentTransform>,
    render_hooks: Option<Arc<RenderHookRegistry>>,
}

impl Layout {
    pub fn new() -> Self {
        Self {
            endpoint: "/_livecell".to_owned(),
            base_path: None,
            command_transport: CommandTransport::default(),
            push_transport: PushTransport::default(),
            favicon: None,
            title_suffix: None,
            theme: None,
            assets: Assets::livecell(),
            asset_base_url: None,
            html_transforms: Vec::new(),
            head_transforms: Vec::new(),
            body_transforms: Vec::new(),
            document_transforms: Vec::new(),
            render_hooks: None,
        }
    }

    /// 配置文档级主题（品牌主色派生变量、圆角、自定义 token 与默认明暗模式）。
    pub fn theme(mut self, theme: PanelTheme) -> Self {
        if let Some(script) = theme.theme_script() {
            self.assets.replace_theme_script(script);
        } else {
            self.assets.replace_theme_script(
                crate::script!(file: "assets/theme.js")
                    .before_alpine()
                    .with_defer(false),
            );
        }
        self.theme = Some(theme);
        self
    }

    pub fn current_theme(&self) -> Option<&PanelTheme> {
        self.theme.as_ref()
    }

    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    /// 覆盖默认框架图标的 `<link rel="icon">` 地址；传入空字符串表示不自动注入默认图标。
    pub fn with_favicon(mut self, href: impl Into<String>) -> Self {
        self.favicon = Some(href.into());
        self
    }

    /// 声明应用级文档标题后缀（例如应用名或产品名），使多应用标签页自动呈现为「页面标题 · 应用名」。
    pub fn with_title_suffix(mut self, suffix: impl Into<String>) -> Self {
        let suffix = suffix.into();
        let trimmed = suffix.trim();
        self.title_suffix = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self
    }

    /// 按 `title_suffix` 组合最终 `<title>`，避免重复追加或让裸路径盖住应用名。
    pub fn format_title(&self, title: &str) -> String {
        format_document_title(Some(title), self.title_suffix.as_deref())
            .unwrap_or_else(|| title.to_owned())
    }

    /// 声明页面所属 Livecell/Panel 前缀（写入根元素的 `data-livecell-base`），使浏览器点击前缀外的原站链接直接整页跳转。
    pub fn with_base_path(mut self, base: impl Into<String>) -> Self {
        self.base_path = Some(base.into());
        self
    }

    pub fn with_styles(mut self, styles: impl IntoIterator<Item = Style>) -> Self {
        self.assets = std::mem::take(&mut self.assets).styles(styles);
        self
    }

    pub fn with_scripts(mut self, scripts: impl IntoIterator<Item = Script>) -> Self {
        self.assets = std::mem::take(&mut self.assets).scripts(scripts);
        self
    }

    /// head 里的 `<link>` 与 `<script>` 改指这个前缀，形如 `<prefix>/<hash>/<public path>`，与 `publish_assets_to` 写出的目录逐段对应。
    /// 只作用于 Layout 自己注册并导出的资产，组件在渲染期带进来的那些继续走 `/_livecell/assets/` fallback 路由，否则会 404。
    pub fn with_asset_base_url(mut self, base_url: impl Into<String>) -> Self {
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

    pub fn with_html<F>(mut self, transform: F) -> Self
    where
        F: Fn(&mut BTreeMap<String, String>) + Send + Sync + 'static,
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

    pub fn with_render_hooks(mut self, registry: Arc<RenderHookRegistry>) -> Self {
        self.render_hooks = Some(registry);
        self
    }

    pub fn render_hooks(&self) -> Option<&Arc<RenderHookRegistry>> {
        self.render_hooks.as_ref()
    }

    /// Layout 自己的样式、脚本与 `with_head` 注入的 head 元素，URL 按 endpoint、本地覆盖与资产前缀算出，与 `document` 里的同一份。
    /// 没有页面连接的宿主页面（例如 Fly 导入页）据此加载主题脚本、runtime 与 Alpine，只让外壳的 Alpine 组件可用。
    pub fn head_tags(&self) -> Vec<HeadTag> {
        let exported = self.assets.source_keys();
        let mut tags = self.assets.head_tags_with_base(&crate::asset::HeadUrls {
            endpoint: &self.endpoint,
            base_url: self.asset_base_url.as_deref(),
            exported: &exported,
        });
        for transform in &self.head_transforms {
            transform(&mut tags);
        }
        self.ensure_theme_style(&mut tags);
        self.ensure_favicon(&mut tags);
        tags
    }

    /// 仅运行 `with_head` 回调产出的应用级 head 元素（favicon、meta、manifest 等），供错误页与独立账户页继承而不重复拉取完整脚本。
    pub fn extra_head_tags(&self) -> Vec<HeadTag> {
        let mut tags = Vec::new();
        for transform in &self.head_transforms {
            transform(&mut tags);
        }
        self.ensure_theme_style(&mut tags);
        self.ensure_favicon(&mut tags);
        tags
    }

    fn default_favicon_tag(&self) -> Option<HeadTag> {
        match self.favicon.as_deref() {
            Some("") => None,
            Some(href) if href.ends_with(".svg") => Some(HeadTag::icon_svg(href)),
            Some(href) => Some(HeadTag::icon(href)),
            None => Some(HeadTag::icon_svg(format!(
                "{}/favicon.svg",
                self.endpoint.trim_end_matches('/')
            ))),
        }
    }

    fn ensure_favicon(&self, tags: &mut Vec<HeadTag>) {
        if has_icon_tag(tags) {
            return;
        }
        if let Some(tag) = self.default_favicon_tag() {
            tags.push(tag);
        }
    }

    fn ensure_theme_style(&self, tags: &mut Vec<HeadTag>) {
        let Some(tag) = self.theme.as_ref().and_then(PanelTheme::style_tag) else {
            return;
        };
        if tags
            .iter()
            .any(|existing| existing.attributes().contains_key("data-kxed-theme-vars"))
        {
            return;
        }
        tags.push(tag);
    }

    fn apply_theme_html_attributes(&self, mut attrs: BTreeMap<String, String>) -> BTreeMap<String, String> {
        let Some(theme) = &self.theme else {
            return attrs;
        };
        match theme.current_default_mode() {
            ThemePreference::Dark => {
                attrs.insert(crate::THEME_ATTRIBUTE.to_owned(), "dark".to_owned());
                attrs.insert("data-kxed-default-theme".to_owned(), "dark".to_owned());
                attrs
            }
            ThemePreference::Light => {
                attrs.insert(crate::THEME_ATTRIBUTE.to_owned(), "light".to_owned());
                attrs.insert("data-kxed-default-theme".to_owned(), "light".to_owned());
                attrs
            }
            ThemePreference::System => attrs,
        }
    }

    /// 只取同步配色脚本的 head 元素：账户页、结果页这类没有 runtime 的宿主页面带上它，才跟随访客选过的明暗方案。
    pub fn theme_script(&self) -> Option<HeadTag> {
        self.head_tags().into_iter().find(HeadTag::is_theme_script)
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

fn has_icon_tag(tags: &[HeadTag]) -> bool {
    tags.iter().any(|tag| {
        matches!(tag, HeadTag::Link(attrs) if attrs
            .get("rel")
            .is_some_and(|rel| matches!(rel.to_ascii_lowercase().as_str(), "icon" | "shortcut icon")))
    })
}

/// 统一文档标题组合规则：「页面标题 · 应用名」。避免重复拼接，且页面标题为空或裸根路径 `/` 时直接用应用名。
pub(crate) fn format_document_title(page: Option<&str>, app: Option<&str>) -> Option<String> {
    let page = page.map(str::trim).filter(|text| !text.is_empty());
    let app = app.map(str::trim).filter(|text| !text.is_empty());
    match (page, app) {
        (None, None) => None,
        (None, Some(app)) | (Some("/"), Some(app)) => Some(app.to_owned()),
        (Some(page), None) => Some(page.to_owned()),
        (Some(page), Some(app)) => {
            if page == app
                || page.ends_with(&format!(" · {app}"))
                || page.ends_with(&format!(" - {app}"))
                || page.ends_with(&format!(" | {app}"))
            {
                Some(page.to_owned())
            } else {
                Some(format!("{page} · {app}"))
            }
        }
    }
}

#[cfg(test)]
mod tests;
