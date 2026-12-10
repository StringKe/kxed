use crate::asset::{AssetDirError, AssetOverrideReport, AssetPublishReport};
use crate::{
    AssetSource, Assets, Document, HeadTag, Html, HtmlHtml, MountedPage, Script, Slot, Style,
};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

mod notices;
mod theme;

pub use notices::NoticeCopy;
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

type HtmlTransform = Arc<dyn Fn(&mut HtmlHtml) + Send + Sync>;
type HeadTransform = Arc<dyn Fn(&mut Vec<HeadTag>) + Send + Sync>;
type BodyTransform = Arc<dyn Fn(&mut Vec<Slot>) + Send + Sync>;
type DocumentTransform = Arc<dyn Fn(&mut Document) + Send + Sync>;

/// 静态 SSR 文档（无 WebSocket 页面连接）的渲染选项：统一经 `Layout::static_document` 共享标题后缀、favicon、`PageHead`、主题脚本、CSS 资产管线与文档钩子。
#[derive(Clone, Debug)]
pub struct StaticDocumentOptions<'a> {
    pub title: &'a str,
    pub lang: &'a str,
    pub dir: Option<&'a str>,
    pub body_class: Option<&'a str>,
    pub body_style: Option<&'a str>,
    /// 为 `true` 时随文档加载完整宿主脚本（theme + runtime + alpine），用于 Panel 静态壳层（账户工作区、导入页）；
    /// 为 `false` 时仅保留样式与 theme 同步脚本，不加载 WebSocket runtime（用于登录、确认页与错误结果页）。
    pub include_scripts: bool,
    /// 为 `true` 时将核心样式直接内联且不引用同源 `/_livecell/assets/`（用于未注册 `LivecellPlugin` 的独立场景）。
    pub inline_core_styles: bool,
    pub extra_styles: &'a [Style],
    pub extra_head: &'a [HeadTag],
    /// 兼容旧 `with_head` 调用方（已自行提供完整 head_tags 时跳过 Layout 自身默认资产，避免覆盖自定义 endpoint）。
    pub(crate) skip_layout_assets: bool,
}

impl<'a> StaticDocumentOptions<'a> {
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            lang: "en",
            dir: None,
            body_class: None,
            body_style: None,
            include_scripts: false,
            inline_core_styles: false,
            extra_styles: &[],
            extra_head: &[],
            skip_layout_assets: false,
        }
    }

    pub fn with_lang(mut self, lang: &'a str) -> Self {
        self.lang = lang;
        self
    }

    pub fn with_dir(mut self, dir: &'a str) -> Self {
        self.dir = Some(dir);
        self
    }

    pub fn with_body_class(mut self, class: &'a str) -> Self {
        self.body_class = Some(class);
        self
    }

    pub fn with_body_style(mut self, style: &'a str) -> Self {
        self.body_style = Some(style);
        self
    }

    pub fn with_scripts(mut self, include_scripts: bool) -> Self {
        self.include_scripts = include_scripts;
        self
    }

    pub fn with_inline_core_styles(mut self, inline: bool) -> Self {
        self.inline_core_styles = inline;
        self
    }

    pub fn with_extra_styles(mut self, styles: &'a [Style]) -> Self {
        self.extra_styles = styles;
        self
    }

    pub fn with_extra_head(mut self, head: &'a [HeadTag]) -> Self {
        self.extra_head = head;
        self
    }
}

/// `page::Layout` 的无冲突别名，与 `fly::panel::PanelShellLayout` 区分文档壳与后台导航布局。
#[allow(dead_code)]
pub type DocumentLayout = Layout;

#[derive(Clone)]
pub struct Layout {
    endpoint: String,
    base_path: Option<String>,
    favicon: Option<String>,
    title_suffix: Option<String>,
    theme: Option<PanelTheme>,
    assets: Assets,
    asset_base_url: Option<String>,
    html_transforms: Vec<HtmlTransform>,
    head_transforms: Vec<HeadTransform>,
    body_transforms: Vec<BodyTransform>,
    document_transforms: Vec<DocumentTransform>,
}

impl Layout {
    pub fn new() -> Self {
        Self {
            endpoint: "/_livecell".to_owned(),
            base_path: None,
            favicon: None,
            title_suffix: None,
            theme: None,
            assets: Assets::livecell(),
            asset_base_url: None,
            html_transforms: Vec::new(),
            head_transforms: Vec::new(),
            body_transforms: Vec::new(),
            document_transforms: Vec::new(),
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

    fn apply_theme_html_attributes(&self, html: HtmlHtml) -> HtmlHtml {
        let Some(theme) = &self.theme else {
            return html;
        };
        match theme.current_default_mode() {
            ThemePreference::Dark => html
                .attr(crate::THEME_ATTRIBUTE, "dark")
                .attr("data-kxed-default-theme", "dark"),
            ThemePreference::Light => html
                .attr(crate::THEME_ATTRIBUTE, "light")
                .attr("data-kxed-default-theme", "light"),
            ThemePreference::System => html,
        }
    }

    /// 只取同步配色脚本的 head 元素：账户页、结果页这类没有 runtime 的宿主页面带上它，才跟随访客选过的明暗方案。
    pub fn theme_script(&self) -> Option<HeadTag> {
        self.head_tags().into_iter().find(HeadTag::is_theme_script)
    }

    pub fn document(&self, title: impl Into<String>, mounted: &MountedPage) -> Document {
        let mut main = Slot::new("main", "div", mounted.html.clone())
            .attribute("data-livecell-page", &mounted.page)
            .attribute("data-livecell-connection", &mounted.connection)
            .attribute("data-livecell-csrf", &mounted.csrf)
            .attribute("data-livecell-revision", mounted.revision.to_string())
            .attribute("data-livecell-endpoint", &self.endpoint);
        if let Some(base) = &self.base_path {
            main = main.attribute("data-livecell-base", base);
        }
        if let Some(guard) = &mounted.guard {
            main = main.attribute("data-livecell-guard", guard);
        }
        if mounted.detached {
            main = main.attribute("data-livecell-detached", "");
        }
        for (attribute, text) in mounted.notices.attributes() {
            main = main.attribute(attribute, text);
        }
        let notifications = Slot::new("notifications", "div", Html::default())
            .attribute("id", "lc-livecell-notifications")
            .attribute("data-livecell-id", "livecell-notifications")
            .attribute("aria-live", "polite");
        // Layout 的 with_html 在其后执行，显式改写 lang 或 dir 时以它为准。
        let mut html = HtmlHtml::new();
        html.attributes_mut().set_lang(mounted.locale.as_str());
        html.attributes_mut()
            .set_dir(mounted.locale.direction().as_str());
        let html = self.apply_theme_html_attributes(html);
        let raw_title = title.into();
        let mut document = Document {
            html,
            title: self.format_title(&raw_title),
            head: {
                let mut tags = vec![
                    HeadTag::charset("utf-8"),
                    HeadTag::meta_name("viewport", "width=device-width,initial-scale=1"),
                ];
                let exported = self.assets.source_keys();
                let mut assets = self.assets.clone();
                assets.extend(&mounted.assets);
                let bundled_keys = assets.collapse_core_styles();
                let mut head_assets = assets.head_tags_with_base(&crate::asset::HeadUrls {
                    endpoint: &self.endpoint,
                    base_url: self.asset_base_url.as_deref(),
                    exported: &exported,
                });
                if let Some(bundled) = bundled_keys {
                    for tag in &mut head_assets {
                        if let Some(attrs) = tag.attributes_mut() {
                            if attrs
                                .get("data-kxed-asset")
                                .is_some_and(|key| key.starts_with("style:file:assets/style.css:"))
                            {
                                attrs.insert("data-kxed-bundle".to_string(), bundled.clone());
                                break;
                            }
                        }
                    }
                }
                tags.extend(head_assets);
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
        self.ensure_theme_style(&mut document.head);
        self.ensure_favicon(&mut document.head);
        document.merge_head(mounted.chrome.head.iter().cloned());
        for transform in &self.body_transforms {
            transform(&mut document.body);
        }
        for transform in &self.document_transforms {
            transform(&mut document);
        }
        document
    }

    /// 渲染无 WebSocket 挂载属性的静态 SSR 文档，与 `Layout::document` 共享同一套标题后缀、`lang`/`dir`、`with_head`、favicon、`STYLE_CSS` 资产管线与 `html`/`body`/`document` 钩子。
    pub fn static_document(&self, options: StaticDocumentOptions<'_>, body: Html) -> String {
        let lang = if options.lang.trim().is_empty() {
            "en"
        } else {
            options.lang
        };
        let dir = options.dir.map(str::to_owned).unwrap_or_else(|| {
            crate::Locale::parse(lang)
                .map_or("ltr", |locale| locale.direction().as_str())
                .to_owned()
        });
        let mut html = HtmlHtml::new();
        html.attributes_mut().set_lang(lang);
        html.attributes_mut().set_dir(dir);
        let html = self.apply_theme_html_attributes(html);

        let mut head = vec![
            HeadTag::charset("utf-8"),
            HeadTag::meta_name("viewport", "width=device-width,initial-scale=1"),
        ];
        let mut included_style_keys: HashSet<String> = Assets::core_style_keys();
        for style in self.assets.styles_slice() {
            included_style_keys.insert(style.source.key());
        }

        let mut deferred_scripts = Vec::new();
        if options.skip_layout_assets {
            // 调用方通过 extra_head 自行提供了样式与脚本，不再重复注入默认 endpoint 资产。
        } else if options.inline_core_styles {
            head.push(HeadTag::inline_style(STYLE_CSS));
            let core_keys = Assets::core_style_keys();
            for style in self.assets.styles_slice() {
                if core_keys.contains(&style.source.key()) {
                    continue;
                }
                push_static_style(&mut head, *style);
            }
        } else {
            let exported = self.assets.source_keys();
            let mut assets = self.assets.clone();
            assets.collapse_core_styles();
            let asset_tags = assets.head_tags_with_base(&crate::asset::HeadUrls {
                endpoint: &self.endpoint,
                base_url: self.asset_base_url.as_deref(),
                exported: &exported,
            });
            for tag in asset_tags {
                if matches!(tag, HeadTag::Script { .. }) {
                    if options.include_scripts || tag.is_theme_script() {
                        deferred_scripts.push(tag);
                    }
                } else {
                    head.push(tag);
                }
            }
        }

        for style in body
            .assets()
            .styles_slice()
            .iter()
            .chain(options.extra_styles.iter())
        {
            if included_style_keys.insert(style.source.key()) {
                push_static_style(&mut head, *style);
            }
        }

        for script in deferred_scripts {
            push_unique_head_tag(&mut head, script);
        }

        let mut body_attributes = BTreeMap::new();
        if let Some(class) = options.body_class.filter(|c| !c.is_empty()) {
            body_attributes.insert("class".to_owned(), class.to_owned());
        }
        if let Some(style) = options.body_style.filter(|s| !s.is_empty()) {
            body_attributes.insert("style".to_owned(), style.to_owned());
        }

        let main = Slot::new(Document::MAIN_SLOT, "div", body);
        let mut document = Document {
            html,
            title: self.format_title(options.title),
            head,
            body_attributes,
            body: vec![main],
        };
        for transform in &self.html_transforms {
            transform(&mut document.html);
        }
        for transform in &self.head_transforms {
            transform(&mut document.head);
        }
        self.ensure_theme_style(&mut document.head);
        self.ensure_favicon(&mut document.head);
        for tag in options.extra_head {
            push_unique_head_tag(&mut document.head, tag.clone());
        }
        for transform in &self.body_transforms {
            transform(&mut document.body);
        }
        for transform in &self.document_transforms {
            transform(&mut document);
        }
        document
            .to_static_html()
            .expect("Layout::static_document produces a valid static HTML document")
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

fn push_static_style(head: &mut Vec<HeadTag>, style: Style) {
    match style.source {
        AssetSource::Remote(url) => head.push(HeadTag::link("stylesheet", url)),
        AssetSource::File { content, .. } => head.push(HeadTag::inline_style(content)),
    }
}

fn push_unique_head_tag(head: &mut Vec<HeadTag>, tag: HeadTag) {
    if tag.is_theme_script() && head.iter().any(HeadTag::is_theme_script) {
        return;
    }
    if let Some(asset_key) = tag.attributes().get("data-kxed-asset") {
        if head
            .iter()
            .any(|existing| existing.attributes().get("data-kxed-asset") == Some(asset_key))
        {
            return;
        }
    }
    HeadTag::upsert(head, tag);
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
