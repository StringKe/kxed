use super::Layout;
use crate::{
    Document, DocumentHookMeta, DocumentHooks, HeadTag, Html, HtmlHtml, Locale, MountedPage, Slot,
};

/// 浏览器端用户主动命令（导航、事件、表单提交）的默认传输通道；WS 始终用于服务端推送与订阅。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandTransport {
    #[default]
    Http,
    Websocket,
}

impl Layout {
    pub fn document(&self, title: impl Into<String>, mounted: &MountedPage) -> Document {
        self.document_with_hooks(title, mounted, None)
    }

    pub fn document_with_hooks(
        &self,
        title: impl Into<String>,
        mounted: &MountedPage,
        hook_meta: Option<&DocumentHookMeta>,
    ) -> Document {
        let mut main = Slot::new("main", "div", mounted.html.clone())
            .attribute("data-livecell-page", &mounted.page)
            .attribute("data-livecell-connection", &mounted.connection)
            .attribute("data-livecell-csrf", &mounted.csrf)
            .attribute("data-livecell-revision", mounted.revision.to_string())
            .attribute("data-livecell-endpoint", &self.endpoint);
        if let Some(base) = &self.base_path {
            main = main.attribute("data-livecell-base", base);
        }
        if self.command_transport == CommandTransport::Websocket {
            main = main.attribute("data-livecell-command-transport", "websocket");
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
        let formatted_title = self.format_title(&raw_title);
        let hooks =
            self.resolve_document_hooks(hook_meta, &formatted_title, false, Some(&mounted.locale));
        let mut document = Document {
            html,
            title: formatted_title,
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
            hooks,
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

    pub(crate) fn resolve_document_hooks(
        &self,
        meta: Option<&DocumentHookMeta>,
        title: &str,
        is_static: bool,
        fallback_locale: Option<&Locale>,
    ) -> DocumentHooks {
        let Some(registry) = self.render_hooks.as_deref() else {
            return DocumentHooks::default();
        };
        DocumentHooks::resolve(registry, meta, title, is_static, fallback_locale)
    }
}
