use super::Layout;
use crate::{Document, DocumentHookMeta, DocumentHooks, HeadTag, Locale, MountedPage, Slot};
use std::collections::BTreeMap;

/// 浏览器端用户主动命令（导航、事件、表单提交）的默认传输通道。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandTransport {
    #[default]
    Http,
    Websocket,
}

/// 浏览器端服务端推送（实时更新、通知、流订阅）的默认传输通道；开放按属性名交由前端 `ClientRegistry` 解析。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PushTransport {
    #[default]
    Sse,
    Websocket,
    WebTransport,
    None,
}

impl PushTransport {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sse => "sse",
            Self::Websocket => "websocket",
            Self::WebTransport => "webtransport",
            Self::None => "none",
        }
    }
}

impl Layout {
    pub fn with_command_transport(mut self, transport: CommandTransport) -> Self {
        self.command_transport = transport;
        self
    }

    pub fn with_push_transport(mut self, transport: PushTransport) -> Self {
        self.push_transport = transport;
        self
    }

    pub fn document(&self, title: impl Into<String>, mounted: &MountedPage) -> Document {
        self.document_with_hooks(title, mounted, None)
    }

    pub fn document_with_hooks(
        &self,
        title: impl Into<String>,
        mounted: &MountedPage,
        hook_meta: Option<&DocumentHookMeta>,
    ) -> Document {
        let mut main_html = mounted.html.clone();
        if let Some(hydrate) = &mounted.hydrate
            && let Ok(json) = hydrate.to_safe_json()
        {
            use kxed_view::RenderSsrExt as _;
            let json_raw = kxed_view::PreEscaped(json.as_str());
            let script = crate::view! {
                <script type="application/json" data-kx-hydrate>{json_raw}</script>
            }
            .render_to_string();
            main_html.push_str(&script);
        }
        let mut main = Slot::new("main", "div", main_html)
            .attribute("data-livecell-page", &mounted.page)
            .attribute("data-livecell-connection", &mounted.connection)
            .attribute("data-livecell-csrf", &mounted.csrf)
            .attribute("data-livecell-revision", mounted.revision.to_string())
            .attribute("data-livecell-endpoint", &self.endpoint)
            .attribute("data-livecell-bundles", crate::asset::bundle_manifest());
        if let Some(base) = &self.base_path {
            main = main.attribute("data-livecell-base", base);
        }
        if self.command_transport == CommandTransport::Websocket {
            main = main.attribute("data-livecell-command-transport", "websocket");
        }
        let push = mounted.chrome.push_transport.unwrap_or(self.push_transport);
        main = main.attribute("data-livecell-push", push.as_str());
        if push != self.push_transport {
            main = main.attribute("data-livecell-push-default", self.push_transport.as_str());
        }
        if let Some(guard) = &mounted.guard {
            main = main.attribute("data-livecell-guard", guard);
        }
        if let Some(scope) = &mounted.viewer_scope {
            main = main.attribute("data-livecell-viewer", scope);
        }
        if mounted.detached {
            main = main.attribute("data-livecell-detached", "");
        }
        for (attribute, text) in mounted.notices.attributes() {
            main = main.attribute(attribute, text);
        }
        let notifications = Slot::new("notifications", "div", "")
            .attribute("id", "lc-livecell-notifications")
            .attribute("data-livecell-id", "livecell-notifications")
            .attribute("aria-live", "polite");
        // 播报区放在页面根之外且先于内容存在：局部更新换不掉它，读屏只念已有区域里新增的文字。
        let announcer = |level: &str| {
            Slot::new(format!("announce-{level}"), "div", "")
                .attribute("id", format!("kxed-announce-{level}"))
                .attribute("class", "kxed-sr-only")
                .attribute("role", "log")
                .attribute("aria-live", level)
                .attribute("aria-relevant", "additions")
        };
        // Layout 的 with_html 在其后执行，显式改写 lang 或 dir 时以它为准。
        let mut html_attributes = BTreeMap::new();
        html_attributes.insert("lang".to_owned(), mounted.locale.as_str().to_owned());
        html_attributes.insert(
            "dir".to_owned(),
            mounted.locale.direction().as_str().to_owned(),
        );
        let html_attributes = self.apply_theme_html_attributes(html_attributes);
        let raw_title = title.into();
        let formatted_title = self.format_title(&raw_title);
        let hooks =
            self.resolve_document_hooks(hook_meta, &formatted_title, false, Some(&mounted.locale));
        let mut document = Document {
            html_attributes,
            title: formatted_title,
            head: {
                let mut tags = vec![
                    HeadTag::charset("utf-8"),
                    HeadTag::meta_name("viewport", "width=device-width,initial-scale=1"),
                ];
                let exported = self.assets.source_keys();
                let mut assets = self.assets.clone();
                assets.extend(&mounted.assets);
                if push == PushTransport::WebTransport {
                    assets = assets.scripts([crate::asset::CLIENTS_SCRIPT]);
                }
                let bundled_keys = assets.collapse_core_styles();
                let mut head_assets = assets.head_tags_with_base(&crate::asset::HeadUrls {
                    endpoint: &self.endpoint,
                    base_url: self.asset_base_url.as_deref(),
                    exported: &exported,
                });
                if let Some(bundled) = bundled_keys {
                    for tag in &mut head_assets {
                        if let Some(attrs) = tag.attributes_mut()
                            && attrs
                                .get("data-kxed-asset")
                                .is_some_and(|key| key.starts_with("style:file:assets/style.css:"))
                        {
                            attrs.insert("data-kxed-bundle".to_string(), bundled.clone());
                            break;
                        }
                    }
                }
                let view_tags =
                    crate::asset::view_assets_to_head_tags(&mounted.view_assets, &self.endpoint);
                let installed: std::collections::HashSet<_> = head_assets
                    .iter()
                    .flat_map(|tag| {
                        let attrs = tag.attributes();
                        attrs
                            .get("data-kxed-asset")
                            .map(String::as_str)
                            .into_iter()
                            .chain(
                                attrs
                                    .get("data-kxed-bundle")
                                    .into_iter()
                                    .flat_map(|keys| keys.split_ascii_whitespace()),
                            )
                    })
                    .collect();
                let (before_alpine, other_view): (Vec<_>, Vec<_>) = view_tags
                    .into_iter()
                    .filter(|tag| {
                        tag.attributes()
                            .get("data-kxed-asset")
                            .is_none_or(|key| !installed.contains(key.as_str()))
                    })
                    .partition(|tag| {
                        tag.attributes()
                            .get("data-kxed-asset-order")
                            .is_some_and(|order| order == "before_alpine")
                    });
                if !before_alpine.is_empty() {
                    let insert_at = head_assets
                        .iter()
                        .position(|tag| {
                            tag.attributes()
                                .get("data-kxed-asset-order")
                                .is_some_and(|order| order == "alpine")
                        })
                        .unwrap_or(head_assets.len());
                    head_assets.splice(insert_at..insert_at, before_alpine);
                }
                tags.extend(head_assets);
                tags.extend(other_view);
                tags
            },
            body_attributes: Default::default(),
            body: vec![
                main,
                notifications,
                announcer("polite"),
                announcer("assertive"),
            ],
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
