use crate::{Assets, Document, HeadTag, Html, HtmlHtml, MountedPage, Script, Slot, Style};
use std::sync::Arc;

pub const ALPINE_VERSION: &str = "3.14.1";
pub const ASSET_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-p1");
pub const STYLE_CSS: &str = concat!(
    include_str!("../assets/livewire.css"),
    include_str!("../assets/components.css"),
    include_str!("../assets/collections.css"),
    include_str!("../assets/tables.css"),
    include_str!("../assets/infolist.css"),
    include_str!("../assets/widget.css"),
    include_str!("../assets/uploads.css"),
    include_str!("../assets/actions.css"),
    include_str!("../assets/notification.css"),
    include_str!("../assets/color.css"),
    include_str!("../assets/layout.css"),
    include_str!("../assets/slots.css"),
    include_str!("../assets/table-tools.css")
);
pub const RUNTIME_JS: &str = include_str!("../assets/runtime.js");
/// 页面能工作所需的最小 Content-Security-Policy。`script-src` 必须带 `'unsafe-eval'`：
/// vendor 的 Alpine 是标准构建，`x-data`、`x-show` 等表达式经 AsyncFunction 构造器求值，
/// 被 CSP 视同 eval，`'unsafe-inline'` 不覆盖这一项。
pub const REQUIRED_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' ws: wss:; base-uri 'none'; frame-ancestors 'none'";

type HtmlTransform = Arc<dyn Fn(&mut HtmlHtml) + Send + Sync>;
type HeadTransform = Arc<dyn Fn(&mut Vec<HeadTag>) + Send + Sync>;
type BodyTransform = Arc<dyn Fn(&mut Vec<Slot>) + Send + Sync>;
type DocumentTransform = Arc<dyn Fn(&mut Document) + Send + Sync>;

#[derive(Clone)]
pub struct Layout {
    endpoint: String,
    assets: Assets,
    html_transforms: Vec<HtmlTransform>,
    head_transforms: Vec<HeadTransform>,
    body_transforms: Vec<BodyTransform>,
    document_transforms: Vec<DocumentTransform>,
}

impl Layout {
    pub fn new() -> Self {
        Self::for_endpoint("/_livewire")
    }

    pub fn for_endpoint(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            assets: Assets::livewire(),
            html_transforms: Vec::new(),
            head_transforms: Vec::new(),
            body_transforms: Vec::new(),
            document_transforms: Vec::new(),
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
        let main = Slot::new("main", "main", mounted.html.clone())
            .attribute("data-livewire-page", &mounted.page)
            .attribute("data-livewire-connection", &mounted.connection)
            .attribute("data-livewire-csrf", &mounted.csrf)
            .attribute("data-livewire-revision", mounted.revision.to_string())
            .attribute("data-livewire-endpoint", &self.endpoint);
        let notifications = Slot::new("notifications", "div", Html::default())
            .attribute("id", "lw-livewire-notifications")
            .attribute("data-livewire-id", "livewire-notifications")
            .attribute("aria-live", "polite");
        let mut document = Document {
            html: HtmlHtml::new(),
            title: title.into(),
            head: {
                let mut tags = vec![
                    HeadTag::charset("utf-8"),
                    HeadTag::meta_name("viewport", "width=device-width,initial-scale=1"),
                ];
                let mut assets = self.assets.clone();
                assets.extend(&mounted.assets);
                tags.extend(assets.head_tags(&self.endpoint));
                tags
            },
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
mod tests {
    use super::*;

    fn mounted() -> MountedPage {
        MountedPage {
            page: "p<".to_string(),
            connection: "c\"".to_string(),
            csrf: "csrf".to_string(),
            session: "session".to_string(),
            revision: 3,
            html: Html::trusted("<div>body</div>"),
            topics: Vec::new(),
            assets: Assets::default(),
        }
    }

    #[test]
    fn document_transforms_html_head_and_named_slots() {
        let layout = Layout::new()
            .with_html(|html| {
                html.attributes_mut().set_lang("ar");
                html.attributes_mut().set_dir("rtl");
            })
            .with_head(|head| head.push(HeadTag::meta_name("plugin", "enabled")))
            .with_body(|body| body.retain(|slot| slot.name != "notifications"));
        let html = layout.document("A & B", &mounted()).to_html().unwrap();
        assert!(html.contains("<html lang=\"ar\" dir=\"rtl\">"));
        assert!(html.contains("<title>A &amp; B</title>"));
        assert!(html.contains("name=\"plugin\""));
        assert!(!html.contains("livewire-notifications"));
        assert!(html.contains("data-livewire-page=\"p&lt;\""));
        assert!(!html.contains("cdn.jsdelivr.net"));
        assert!(html.contains("/_livewire/assets/"));
        assert!(html.contains("/runtime.js"));
    }

    #[test]
    fn inline_script_keeps_operators_and_escapes_only_raw_end_tags() {
        let layout = Layout::new()
            .scripts([crate::script!(inline: r#"if (1 < 2) { window.value = "</ScRiPt>" }"#)]);
        let mounted = mounted();
        let rendered = layout.document("inline", &mounted).to_html().unwrap();

        assert!(rendered.contains(r#"if (1 < 2)"#));
        assert!(rendered.contains(r#"\x3c/ScRiPt>"#));
        assert!(!rendered.contains(r#""</ScRiPt>""#));
    }

    #[test]
    fn document_rejects_removing_the_livewire_main_contract() {
        let document = Layout::new()
            .with_body(|body| body.retain(|slot| slot.name != "main"))
            .document("invalid", &mounted());
        assert_eq!(document.to_html(), Err(crate::DocumentError::MissingMain));
    }

    #[test]
    fn document_rejects_names_that_break_tag_boundaries() {
        let mut invalid_tag = Layout::new().document("invalid", &mounted());
        invalid_tag.body[0].tag = "main onload=alert(1)".to_string();
        assert!(matches!(
            invalid_tag.to_html(),
            Err(crate::DocumentError::InvalidTag(_))
        ));

        let mut invalid_attribute = Layout::new().document("invalid", &mounted());
        invalid_attribute.body[0]
            .attributes
            .insert("x onload".to_string(), "alert(1)".to_string());
        assert!(matches!(
            invalid_attribute.to_html(),
            Err(crate::DocumentError::InvalidAttribute(_))
        ));
    }

    #[test]
    fn runtime_bundle_has_core_transport_and_morph_paths_only() {
        for required in [
            "new WebSocket",
            "method:",
            "POST",
            ".morph(",
            "requestAnimationFrame",
            "getElementById",
            "Unsafe navigate URL",
            "kxed:effect",
            // remount 与 store 快照是恢复合同：TS 改了但忘跑 vp run bundle 时在这里直接 FAIL。
            "remount",
            "data-livewire-store",
        ] {
            assert!(RUNTIME_JS.contains(required), "missing {required}");
        }
        // vendor 的 Alpine 用 AsyncFunction 求值表达式，REQUIRED_CSP 必须放行 unsafe-eval，
        // 否则按合同配置 CSP 的部署每个字段都抛 EvalError。
        assert!(include_str!("../assets/vendor/alpine.min.js")
            .contains("getPrototypeOf(async function"));
        assert!(REQUIRED_CSP.contains("script-src 'self' 'unsafe-inline' 'unsafe-eval'"));
        for forbidden in ["CSS.escape", "location.reload", "notification_read"] {
            assert!(
                !RUNTIME_JS.contains(forbidden),
                "core runtime contains {forbidden}"
            );
        }
    }
}
