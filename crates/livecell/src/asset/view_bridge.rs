use super::{AssetDescriptor, AssetDescriptorSource, ScriptOrder, render};
use crate::{HeadTag, ViewAsset};

pub(crate) const DEFAULT_ENDPOINT: &str = "/_livecell";

fn source(url: &str) -> (String, AssetDescriptorSource, ScriptOrder) {
    if let Some(file) = url
        .strip_prefix(DEFAULT_ENDPOINT)
        .and_then(|path| path.strip_prefix("/assets/"))
        .and_then(super::resolve_source)
    {
        let order = ScriptOrder::Application;
        #[cfg(feature = "sdui")]
        let order = if file == crate::sdui::bundles::SDUI_COMPONENTS_SCRIPT.source
            || file == crate::sdui::bundles::FORM_WIDGETS_SCRIPT.source
            || file == crate::sdui::bundles::RICHTEXT_SCRIPT.source
        {
            ScriptOrder::BeforeAlpine
        } else {
            order
        };
        return (file.key(), render::descriptor_source(file), order);
    }
    (
        format!("remote:{url}"),
        AssetDescriptorSource::Remote {
            url: url.to_owned().into(),
        },
        ScriptOrder::Application,
    )
}

fn descriptor(item: &ViewAsset) -> Option<AssetDescriptor> {
    match item {
        ViewAsset::StyleSheet { href, .. } if crate::is_safe_url(href) => {
            let (key, source, _) = source(href);
            Some(AssetDescriptor::Style {
                key: format!("style:{key}"),
                source,
            })
        }
        ViewAsset::Script {
            src,
            defer,
            is_module,
            ..
        } if crate::is_safe_url(src) => {
            let (key, source, order) = source(src);
            Some(AssetDescriptor::Script {
                key: format!("script:{key}"),
                source,
                defer: *defer,
                module: *is_module,
                order,
            })
        }
        _ => None,
    }
}

pub(crate) fn view_assets_to_descriptors(assets: &kxed_view::Assets) -> Vec<AssetDescriptor> {
    assets.iter().filter_map(descriptor).collect()
}

pub(crate) fn view_assets_to_head_tags(assets: &kxed_view::Assets, endpoint: &str) -> Vec<HeadTag> {
    let mut out = Vec::with_capacity(assets.len());
    for item in assets.items() {
        match item {
            ViewAsset::StyleSheet { integrity, .. } | ViewAsset::Script { integrity, .. } => {
                let Some(asset) = descriptor(item) else {
                    continue;
                };
                let mut tag = render::head_tag(endpoint, None, asset);
                if let (Some(attrs), Some(integrity)) = (tag.attributes_mut(), integrity) {
                    attrs.insert("integrity".to_owned(), integrity.clone());
                    attrs.insert("crossorigin".to_owned(), "anonymous".to_owned());
                }
                out.push(tag);
            }
            ViewAsset::InlineCss { key, css } => {
                let mut tag = HeadTag::inline_style(css.clone());
                if let Some(attrs) = tag.attributes_mut() {
                    attrs.insert("data-kx-asset".to_owned(), key.clone());
                }
                out.push(tag);
            }
            ViewAsset::Meta { name, content } => out.push(HeadTag::meta_name(name, content)),
            ViewAsset::Link { rel, href, r#as } if crate::is_safe_url(href) => {
                let mut tag = HeadTag::link(rel, href);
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
