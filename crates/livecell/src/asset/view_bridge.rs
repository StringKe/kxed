use super::{AssetDescriptor, AssetDescriptorSource, ScriptOrder};
use crate::HeadTag;
use std::borrow::Cow;

/// 将 `kxed-view` 渲染期上浮的资源清单转换为 wire `AssetDescriptor`（用于增量事件与推送响应）。
pub(crate) fn view_assets_to_descriptors(assets: &kxed_view::Assets) -> Vec<AssetDescriptor> {
    let mut out = Vec::new();
    for item in assets.items() {
        match item {
            crate::ViewAsset::StyleSheet { href, .. } if crate::is_safe_url(href) => {
                out.push(AssetDescriptor::Style {
                    key: item.dedup_key(),
                    source: AssetDescriptorSource::Remote {
                        url: Cow::Owned(href.clone()),
                    },
                });
            }
            crate::ViewAsset::Script {
                src,
                defer,
                is_module,
                ..
            } if crate::is_safe_url(src) => {
                let order = if src.ends_with("/kxed-sdui-components.js") {
                    ScriptOrder::BeforeAlpine
                } else {
                    ScriptOrder::Application
                };
                out.push(AssetDescriptor::Script {
                    key: item.dedup_key(),
                    source: AssetDescriptorSource::Remote {
                        url: Cow::Owned(src.clone()),
                    },
                    defer: *defer,
                    module: *is_module,
                    order,
                });
            }
            _ => {}
        }
    }
    out
}

/// 将 `kxed-view` 渲染期上浮的资源清单转换为 `<head>` 强类型 `HeadTag` 列表。
pub(crate) fn view_assets_to_head_tags(assets: &kxed_view::Assets) -> Vec<HeadTag> {
    let mut out = Vec::new();
    for item in assets.items() {
        match item {
            crate::ViewAsset::StyleSheet { href, integrity } if crate::is_safe_url(href) => {
                let mut tag = HeadTag::link("stylesheet", href.clone());
                if let Some(attrs) = tag.attributes_mut() {
                    attrs.insert("data-kxed-asset".to_owned(), item.dedup_key());
                    if let Some(int) = integrity {
                        attrs.insert("integrity".to_owned(), int.clone());
                        attrs.insert("crossorigin".to_owned(), "anonymous".to_owned());
                    }
                }
                out.push(tag);
            }
            crate::ViewAsset::Script {
                src,
                defer,
                is_module,
                integrity,
            } if crate::is_safe_url(src) => {
                let mut attrs = std::collections::BTreeMap::new();
                attrs.insert("src".to_owned(), src.clone());
                attrs.insert("data-kxed-asset".to_owned(), item.dedup_key());
                if src.ends_with("/kxed-sdui-components.js") {
                    attrs.insert(
                        "data-kxed-asset-order".to_owned(),
                        "before_alpine".to_owned(),
                    );
                }
                if *is_module {
                    attrs.insert("type".to_owned(), "module".to_owned());
                }
                if *defer {
                    attrs.insert("defer".to_owned(), String::new());
                }
                if let Some(int) = integrity {
                    attrs.insert("integrity".to_owned(), int.clone());
                    attrs.insert("crossorigin".to_owned(), "anonymous".to_owned());
                }
                out.push(HeadTag::Script {
                    attributes: attrs,
                    content: None,
                });
            }
            crate::ViewAsset::InlineCss { key, css } => {
                let mut tag = HeadTag::inline_style(css.clone());
                if let Some(attrs) = tag.attributes_mut() {
                    attrs.insert("data-kx-asset".to_owned(), key.clone());
                }
                out.push(tag);
            }
            crate::ViewAsset::Meta { name, content } => {
                out.push(HeadTag::meta_name(name.clone(), content.clone()));
            }
            crate::ViewAsset::Link { rel, href, r#as } if crate::is_safe_url(href) => {
                let mut tag = HeadTag::link(rel.clone(), href.clone());
                if let (Some(as_val), Some(attrs)) = (r#as, tag.attributes_mut()) {
                    attrs.insert("as".to_owned(), as_val.clone());
                }
                out.push(tag);
            }
            _ => {}
        }
    }
    out
}
