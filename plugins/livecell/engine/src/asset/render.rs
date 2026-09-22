use super::{
    content_hash, AssetDescriptor, AssetDescriptorSource, AssetSource, Script, ScriptOrder, Style,
};
use crate::HeadTag;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

/// head 里每个 File 资产的 URL 前缀来源。`base_url` 只对 `exported` 里的源生效：
/// 渲染期由组件带进来的资产没有被导出到 publish_dir，改写前缀会让它们直接 404。
pub(crate) struct HeadUrls<'a> {
    pub endpoint: &'a str,
    pub base_url: Option<&'a str>,
    pub exported: &'a HashSet<String>,
}

impl<'a> HeadUrls<'a> {
    pub(crate) fn for_endpoint(endpoint: &'a str) -> Self {
        Self {
            endpoint,
            base_url: None,
            exported: empty_keys(),
        }
    }
}

/// `HeadUrls::for_endpoint` 的空集合是常量语义，每次构造一个新 HashSet 只是噪音。
fn empty_keys() -> &'static HashSet<String> {
    static EMPTY: OnceLock<HashSet<String>> = OnceLock::new();
    EMPTY.get_or_init(HashSet::new)
}

pub(super) fn render_assets(
    urls: &HeadUrls<'_>,
    styles: &[Style],
    scripts: &[Script],
) -> Vec<HeadTag> {
    render_descriptors(styles, scripts)
        .into_iter()
        .map(|asset| {
            let base = base_for(urls, asset.key());
            head_tag(urls.endpoint, base, asset)
        })
        .collect()
}

/// descriptor key 恒为 `<kind>:<source key>`，去掉第一段就得到 `Assets::source_keys`
/// 用的同一个键，导出集合因此可以直接判定。
fn base_for<'a>(urls: &HeadUrls<'a>, descriptor_key: &str) -> Option<&'a str> {
    let source_key = descriptor_key.split_once(':')?.1;
    urls.base_url.filter(|_| urls.exported.contains(source_key))
}

pub(super) fn render_descriptors(styles: &[Style], scripts: &[Script]) -> Vec<AssetDescriptor> {
    let mut assets = Vec::new();
    let mut seen = HashSet::new();
    for style in styles
        .iter()
        .filter(|asset| {
            matches!(
                asset.source,
                AssetSource::File { .. } | AssetSource::Remote(_)
            )
        })
        .chain(
            styles
                .iter()
                .filter(|asset| matches!(asset.source, AssetSource::Inline(_))),
        )
    {
        if !seen.insert(style.source.key()) {
            continue;
        }
        assets.push(AssetDescriptor::Style {
            key: format!("style:{}", style.source.key()),
            source: descriptor_source(style.source),
        });
    }

    seen.clear();
    for script in [
        ScriptOrder::BeforeAlpine,
        ScriptOrder::Alpine,
        ScriptOrder::Application,
    ]
    .into_iter()
    .flat_map(|order| scripts.iter().filter(move |script| script.order == order))
    {
        if !seen.insert(script.source.key()) {
            continue;
        }
        assets.push(AssetDescriptor::Script {
            key: format!("script:{}", script.source.key()),
            source: descriptor_source(script.source),
            defer: script.defer,
            module: script.module,
            order: script.order,
        });
    }
    assets
}

fn descriptor_source(source: AssetSource) -> AssetDescriptorSource {
    match source {
        AssetSource::File { content, .. } => AssetDescriptorSource::File {
            url: format!(
                "assets/{:016x}/{}",
                content_hash(content),
                source.public_path().expect("file asset path")
            ),
        },
        AssetSource::Inline(content) => AssetDescriptorSource::Inline {
            content: content.into(),
        },
        AssetSource::Remote(url) => AssetDescriptorSource::Remote { url: url.into() },
    }
}

fn head_tag(endpoint: &str, base: Option<&str>, asset: AssetDescriptor) -> HeadTag {
    match asset {
        AssetDescriptor::Style { key, source } => match source {
            AssetDescriptorSource::Inline { content } => HeadTag::Style {
                attributes: BTreeMap::from([
                    ("data-inline".to_string(), "true".to_string()),
                    ("data-kxed-asset".to_string(), key),
                ]),
                content: static_head_content(content),
            },
            source => {
                let mut tag = HeadTag::link("stylesheet", source_url(endpoint, base, &source));
                tag.attributes_mut()
                    .expect("link attributes")
                    .insert("data-kxed-asset".to_string(), key);
                tag
            }
        },
        AssetDescriptor::Script {
            key,
            source,
            defer,
            module,
            order,
        } => {
            let mut attributes = BTreeMap::from([
                ("data-kxed-asset".to_string(), key),
                (
                    "data-kxed-asset-order".to_string(),
                    order_name(order).to_string(),
                ),
            ]);
            if defer {
                attributes.insert("defer".to_string(), "defer".to_string());
            }
            if module {
                attributes.insert("type".to_string(), "module".to_string());
            }
            match source {
                AssetDescriptorSource::Inline { content } => {
                    attributes.insert("data-inline".to_string(), "true".to_string());
                    HeadTag::Script {
                        attributes,
                        content: Some(static_head_content(content)),
                    }
                }
                source => {
                    attributes.insert("src".to_string(), source_url(endpoint, base, &source));
                    HeadTag::Script {
                        attributes,
                        content: None,
                    }
                }
            }
        }
    }
}

/// head_tags 的输入恒由编译期 AssetSource 派生，content 按构造恒为 Borrowed；
/// Owned 分支只为满足 HeadTag 的 'static 签名存在，按构造不可达。
fn static_head_content(content: Cow<'static, str>) -> &'static str {
    match content {
        Cow::Borrowed(content) => content,
        Cow::Owned(content) => Box::leak(content.into_boxed_str()),
    }
}

/// descriptor 的 File url 恒为 `assets/<hash>/<public path>`。base_url 直接替换
/// `<endpoint>/assets` 这一段，导出目录的结构因此与 URL 逐段对应。
fn source_url(endpoint: &str, base: Option<&str>, source: &AssetDescriptorSource) -> String {
    match source {
        AssetDescriptorSource::File { url } => match base {
            Some(base) => format!(
                "{}/{}",
                base.trim_end_matches('/'),
                url.strip_prefix("assets/").unwrap_or(url)
            ),
            None => format!("{}/{}", endpoint.trim_end_matches('/'), url),
        },
        AssetDescriptorSource::Remote { url } => url.to_string(),
        AssetDescriptorSource::Inline { .. } => unreachable!("inline assets have no URL"),
    }
}

fn order_name(order: ScriptOrder) -> &'static str {
    match order {
        ScriptOrder::BeforeAlpine => "before_alpine",
        ScriptOrder::Alpine => "alpine",
        ScriptOrder::Application => "application",
    }
}
