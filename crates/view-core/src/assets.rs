//! 随渲染上浮去重的静态资源收集体系（彻底消除逐节点 `Assets` 克隆）。

use crate::buffer::{is_safe_url, HtmlBuffer};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// 页面级静态资源条目（由组件或插件在渲染期间通过 `RenderSink::push_asset` 上浮）。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Asset {
    StyleSheet {
        href: String,
        integrity: Option<String>,
    },
    Script {
        src: String,
        defer: bool,
        is_module: bool,
        integrity: Option<String>,
    },
    InlineCss {
        key: String,
        css: String,
    },
    Meta {
        name: String,
        content: String,
    },
    Link {
        rel: String,
        href: String,
        r#as: Option<String>,
    },
}

impl Asset {
    /// 用于去重的稳定逻辑键。
    pub fn dedup_key(&self) -> String {
        match self {
            Self::StyleSheet { href, .. } => format!("css:{href}"),
            Self::Script { src, .. } => format!("js:{src}"),
            Self::InlineCss { key, .. } => format!("inline-css:{key}"),
            Self::Meta { name, .. } => format!("meta:{name}"),
            Self::Link { rel, href, .. } => format!("link:{rel}:{href}"),
        }
    }

    /// 渲染为 `<head>` 中的安全 HTML 标签（含 URL 安全校验与转义）。
    pub fn render_head_tag(&self, buf: &mut HtmlBuffer) {
        match self {
            Self::StyleSheet { href, integrity } => {
                if !is_safe_url(href) {
                    return;
                }
                buf.push_static("<link rel=\"stylesheet\" href=\"");
                buf.push_attr_escaped(href);
                buf.push_static("\"");
                if let Some(int) = integrity {
                    buf.push_static(" integrity=\"");
                    buf.push_attr_escaped(int);
                    buf.push_static("\" crossorigin=\"anonymous\"");
                }
                buf.push_static(">");
            }
            Self::Script {
                src,
                defer,
                is_module,
                integrity,
            } => {
                if !is_safe_url(src) {
                    return;
                }
                buf.push_static("<script src=\"");
                buf.push_attr_escaped(src);
                buf.push_static("\"");
                if *is_module {
                    buf.push_static(" type=\"module\"");
                }
                if *defer {
                    buf.push_static(" defer");
                }
                if let Some(int) = integrity {
                    buf.push_static(" integrity=\"");
                    buf.push_attr_escaped(int);
                    buf.push_static("\" crossorigin=\"anonymous\"");
                }
                buf.push_static("></script>");
            }
            Self::InlineCss { key, css } => {
                buf.push_static("<style data-kx-asset=\"");
                buf.push_attr_escaped(key);
                buf.push_static("\">");
                // 防止 `</style>` 闭合注入
                let safe_css = css.replace("</style", "<\\/style");
                buf.push_raw(&safe_css);
                buf.push_static("</style>");
            }
            Self::Meta { name, content } => {
                buf.push_static("<meta name=\"");
                buf.push_attr_escaped(name);
                buf.push_static("\" content=\"");
                buf.push_attr_escaped(content);
                buf.push_static("\">");
            }
            Self::Link { rel, href, r#as } => {
                if !is_safe_url(href) {
                    return;
                }
                buf.push_static("<link rel=\"");
                buf.push_attr_escaped(rel);
                buf.push_static("\" href=\"");
                buf.push_attr_escaped(href);
                buf.push_static("\"");
                if let Some(as_val) = r#as {
                    buf.push_static(" as=\"");
                    buf.push_attr_escaped(as_val);
                    buf.push_static("\"");
                }
                buf.push_static(">");
            }
        }
    }
}

/// 渲染期资源收集器：单次页面渲染共用一个实例，保序去重，避免每节点克隆。
#[derive(Clone, Debug, Default)]
pub struct AssetCollector {
    seen: HashSet<String>,
    items: Vec<Asset>,
}

impl AssetCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, asset: Asset) {
        let key = asset.dedup_key();
        if self.seen.insert(key) {
            self.items.push(asset);
        }
    }

    /// 以预先计算的 [Asset::dedup_key] 判重，重复渲染静态资源时无需构造新的 URL。
    pub fn contains_key(&self, key: &str) -> bool {
        self.seen.contains(key)
    }

    pub fn extend_assets(&mut self, other: &Assets) {
        for item in other.items() {
            self.push(item.clone());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.seen.clear();
        self.items.clear();
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self) -> &[Asset] {
        &self.items
    }

    pub fn as_slice(&self) -> &[Asset] {
        &self.items
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Asset> {
        self.items.iter()
    }

    pub fn finish(self) -> Assets {
        Assets { items: self.items }
    }
}

/// 渲染完成后的去重资源清单。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assets {
    items: Vec<Asset>,
}

impl Assets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[Asset] {
        &self.items
    }

    pub fn as_slice(&self) -> &[Asset] {
        &self.items
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Asset> {
        self.items.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn render_head_tags(&self, buf: &mut HtmlBuffer) {
        for item in &self.items {
            item.render_head_tag(buf);
        }
    }
}
