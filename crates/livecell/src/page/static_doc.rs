use super::{Layout, STYLE_CSS};
use crate::{
    AssetCollector, AssetSource, Assets, Document, DocumentHookMeta, HeadTag, HtmlBuffer,
    RenderSink, RenderSsr, Slot, Style,
};
use std::collections::{BTreeMap, HashSet};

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
    pub hook_meta: Option<&'a DocumentHookMeta>,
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
            hook_meta: None,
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

    pub fn with_hook_meta(mut self, meta: &'a DocumentHookMeta) -> Self {
        self.hook_meta = Some(meta);
        self
    }
}

impl Layout {
    /// 渲染无 WebSocket 挂载属性的静态 SSR 文档，与 `Layout::document` 共享同一套标题后缀、`lang`/`dir`、`with_head`、favicon、`STYLE_CSS` 资产管线与 `html`/`body`/`document` 钩子。
    pub fn static_document(
        &self,
        options: StaticDocumentOptions<'_>,
        body: impl RenderSsr,
    ) -> String {
        let mut buf = HtmlBuffer::new();
        let mut view_assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut view_assets);
        body.render_to(&mut sink);
        let body_html = buf.into_string();
        let view_assets = view_assets.finish();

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
        let mut html_attributes = BTreeMap::new();
        html_attributes.insert("lang".to_owned(), lang.to_owned());
        html_attributes.insert("dir".to_owned(), dir);
        let html_attributes = self.apply_theme_html_attributes(html_attributes);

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
                if tag.is_theme_script() {
                    push_unique_head_tag(&mut head, tag);
                } else if matches!(tag, HeadTag::Script { .. }) {
                    if options.include_scripts {
                        deferred_scripts.push(tag);
                    }
                } else {
                    head.push(tag);
                }
            }
        }

        for style in options.extra_styles.iter() {
            if included_style_keys.insert(style.source.key()) {
                push_static_style(&mut head, *style);
            }
        }

        for tag in crate::asset::view_assets_to_head_tags(&view_assets, &self.endpoint) {
            push_unique_head_tag(&mut head, tag);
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

        let main = Slot::new(Document::MAIN_SLOT, "div", body_html);
        let formatted_title = self.format_title(options.title);
        let parsed_locale = crate::Locale::parse(lang).ok();
        let hooks = self.resolve_document_hooks(
            options.hook_meta,
            &formatted_title,
            true,
            parsed_locale.as_ref(),
        );
        let mut document = Document {
            html_attributes,
            title: formatted_title,
            head,
            body_attributes,
            body: vec![main],
            hooks,
        };
        for transform in &self.html_transforms {
            transform(&mut document.html_attributes);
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
