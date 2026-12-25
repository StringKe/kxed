use super::bundle::AssetSourceKey;
use super::{
    AssetDescriptor, AssetDescriptorSource, AssetSource, Script, ScriptOrder, Style,
    static_content_hash,
};
use crate::HeadTag;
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
    let descriptors = render_descriptors(styles, scripts);
    // 同步前置脚本（如 theme.js）排在所有 <link rel="stylesheet"> 之前，冷缓存下不被样式请求瀑布阻塞而产生 FOUC。
    let (blocking_head, rest): (Vec<_>, Vec<_>) = descriptors.into_iter().partition(|asset| {
        matches!(
            asset,
            AssetDescriptor::Script {
                defer: false,
                order: ScriptOrder::BeforeAlpine,
                ..
            }
        )
    });
    blocking_head
        .into_iter()
        .chain(rest)
        .map(|asset| {
            let base = base_for(urls, asset.key());
            head_tag(urls.endpoint, base, asset)
        })
        .collect()
}

/// descriptor key 恒为 `<kind>:<source key>`，去掉第一段就得到 `Assets::source_keys` 用的同一个键，导出集合因此可以直接判定。
fn base_for<'a>(urls: &HeadUrls<'a>, descriptor_key: &str) -> Option<&'a str> {
    let source_key = descriptor_key.split_once(':')?.1;
    urls.base_url.filter(|_| urls.exported.contains(source_key))
}

pub(super) fn render_descriptors(styles: &[Style], scripts: &[Script]) -> Vec<AssetDescriptor> {
    let mut assets = Vec::with_capacity(styles.len() + scripts.len());
    let mut seen = HashSet::new();
    for style in styles {
        if !seen.insert(AssetSourceKey::from_source(style.source)) {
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
        if !seen.insert(AssetSourceKey::from_source(script.source)) {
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

pub(super) fn descriptor_source(source: AssetSource) -> AssetDescriptorSource {
    match source {
        AssetSource::File { content, .. } => AssetDescriptorSource::File {
            url: format!(
                "assets/{:016x}/{}",
                static_content_hash(content),
                source.public_path().expect("file asset path")
            ),
        },
        AssetSource::Remote(url) => AssetDescriptorSource::Remote { url: url.into() },
    }
}

pub(super) fn head_tag(endpoint: &str, base: Option<&str>, asset: AssetDescriptor) -> HeadTag {
    match asset {
        AssetDescriptor::Style { key, source } => {
            let mut tag = HeadTag::link("stylesheet", source_url(endpoint, base, &source));
            tag.attributes_mut()
                .expect("link attributes")
                .insert("data-kxed-asset".to_string(), key);
            tag
        }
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
            attributes.insert("src".to_string(), source_url(endpoint, base, &source));
            HeadTag::Script {
                attributes,
                content: None,
            }
        }
    }
}

/// descriptor 的 File url 恒为 `assets/<hash>/<public path>`。base_url 直接替换 `<endpoint>/assets` 这一段，导出目录的结构因此与 URL 逐段对应。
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
    }
}

fn order_name(order: ScriptOrder) -> &'static str {
    match order {
        ScriptOrder::BeforeAlpine => "before_alpine",
        ScriptOrder::Alpine => "alpine",
        ScriptOrder::Application => "application",
    }
}
