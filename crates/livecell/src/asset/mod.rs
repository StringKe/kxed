use crate::HeadTag;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{OnceLock, PoisonError, RwLock};

mod bundle;
mod compiled;
mod dir;
mod local;
mod macros;
mod publish;
mod render;

pub(crate) use compiled::{resolve as resolve_compiled, resolve_remote, resolve_source};
#[doc(hidden)]
pub use compiled::{CompiledAsset, CompiledRemote};
pub use dir::{ensure_directory as check_asset_directory, AssetDirError};
pub use local::AssetOverrideReport;
pub use publish::AssetPublishReport;
pub(crate) use render::HeadUrls;

/// 资产只有同源文件与远程 URL 两种来源：页面 CSP 是 `script-src 'self'`，内联脚本不会执行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetSource {
    File {
        logical_path: &'static str,
        content: &'static str,
    },
    Remote(&'static str),
}

impl AssetSource {
    pub fn content(self) -> &'static str {
        match self {
            Self::File { content, .. } | Self::Remote(content) => content,
        }
    }

    /// 去重与浏览器登记用的源 key：`file:{logical_path}:{hash}` 或 `remote:{url}`。
    pub fn key(self) -> String {
        match self {
            Self::File {
                logical_path,
                content,
            } => format!("file:{logical_path}:{:016x}", static_content_hash(content)),
            Self::Remote(url) => format!("remote:{url}"),
        }
    }

    pub(super) fn public_path(self) -> Option<&'static str> {
        match self {
            Self::File { logical_path, .. } => {
                Some(logical_path.strip_prefix("assets/").unwrap_or(logical_path))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub source: AssetSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Script {
    pub source: AssetSource,
    pub defer: bool,
    pub module: bool,
    pub order: ScriptOrder,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptOrder {
    BeforeAlpine,
    Alpine,
    #[default]
    Application,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssetDescriptorSource {
    File { url: String },
    Remote { url: Cow<'static, str> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssetDescriptor {
    Style {
        key: String,
        source: AssetDescriptorSource,
    },
    Script {
        key: String,
        source: AssetDescriptorSource,
        defer: bool,
        module: bool,
        order: ScriptOrder,
    },
}

impl AssetDescriptor {
    pub fn key(&self) -> &str {
        match self {
            Self::Style { key, .. } | Self::Script { key, .. } => key,
        }
    }
}

impl Script {
    pub fn with_defer(mut self, defer: bool) -> Self {
        self.defer = defer;
        self
    }

    pub fn with_module(mut self, module: bool) -> Self {
        self.module = module;
        self
    }

    pub fn before_alpine(mut self) -> Self {
        self.order = ScriptOrder::BeforeAlpine;
        self
    }

    pub fn alpine_core(mut self) -> Self {
        self.order = ScriptOrder::Alpine;
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Assets {
    styles: Vec<Style>,
    scripts: Vec<Script>,
}

impl Assets {
    pub fn livecell() -> Self {
        Self {
            styles: bundle::core_styles(),
            // 主题脚本不能 defer：它要在首次绘制前把配色属性写到 <html> 上，否则深色偏好会闪一下浅色。
            scripts: vec![
                crate::script!(file: "assets/theme.js")
                    .before_alpine()
                    .with_defer(false),
                crate::script!(file: "assets/runtime.js").before_alpine(),
                crate::script!(file: "assets/vendor/alpine-csp.min.js").alpine_core(),
            ],
        }
    }

    pub fn styles(mut self, styles: impl IntoIterator<Item = Style>) -> Self {
        self.styles.extend(styles);
        self
    }

    pub fn scripts(mut self, scripts: impl IntoIterator<Item = Script>) -> Self {
        self.scripts.extend(scripts);
        self
    }

    pub(crate) fn replace_theme_script(&mut self, script: Script) {
        if let Some(slot) = self.scripts.iter_mut().find(|existing| {
            matches!(
                existing.source,
                AssetSource::File {
                    logical_path: "assets/theme.js",
                    ..
                }
            )
        }) {
            *slot = script;
        } else {
            self.scripts.insert(0, script);
        }
    }

    pub fn extend(&mut self, other: &Self) {
        bundle::extend_unique(&mut self.styles, &other.styles, |asset| asset.source);
        bundle::extend_unique(&mut self.scripts, &other.scripts, |asset| asset.source);
    }

    pub fn file(&self, request_path: &str) -> Option<&'static str> {
        self.file_source(request_path).map(AssetSource::content)
    }

    pub(crate) fn file_source(&self, request_path: &str) -> Option<AssetSource> {
        let (expected_hash, logical_path) = request_path
            .split_once('/')
            .and_then(|(hash, path)| {
                u64::from_str_radix(hash, 16)
                    .ok()
                    .map(|hash| (Some(hash), path))
            })
            .unwrap_or((None, request_path));
        self.styles
            .iter()
            .map(|asset| asset.source)
            .chain(
                self.has_unmodified_core_styles()
                    .then(|| bundle::core_style_bundle().source),
            )
            .chain(self.scripts.iter().map(|asset| asset.source))
            .find(|source| match source {
                AssetSource::File {
                    logical_path: candidate,
                    content,
                } => {
                    (*candidate == logical_path
                        || candidate.strip_prefix("assets/") == Some(logical_path))
                        && expected_hash.is_none_or(|hash| hash == static_content_hash(content))
                }
                AssetSource::Remote(_) => false,
            })
    }

    pub(crate) fn remote(&self, url: &str) -> Option<&'static str> {
        self.styles
            .iter()
            .map(|asset| asset.source)
            .chain(self.scripts.iter().map(|asset| asset.source))
            .find_map(|source| match source {
                AssetSource::Remote(candidate) if candidate == url => Some(candidate),
                _ => None,
            })
    }

    pub(crate) fn styles_slice(&self) -> &[Style] {
        &self.styles
    }

    pub(crate) fn core_style_keys() -> HashSet<String> {
        bundle::core_style_keys()
    }

    pub fn head_tags(&self, endpoint: &str) -> Vec<HeadTag> {
        self.head_tags_with_base(&render::HeadUrls::for_endpoint(endpoint))
    }

    pub(crate) fn head_tags_with_base(&self, urls: &render::HeadUrls<'_>) -> Vec<HeadTag> {
        render::render_assets(urls, &self.styles, &self.scripts)
    }

    /// 启动时读一次：命中的资产用磁盘内容重算 content hash，URL 随内容变化，静态服务才敢对它发 `immutable`。
    /// 改了本地文件要重启进程，否则页面里写死的 hash 与后续资产请求会错位。
    pub fn override_from_dir(&mut self, dir: &Path) -> Result<AssetOverrideReport, AssetDirError> {
        local::apply(&mut self.styles, &mut self.scripts, dir)
    }

    /// 把当前生效的 File 资产导出到 `dir/<hash>/<public path>`，供反向代理或 CDN 直接服务。
    /// 必须在 `override_from_dir` 之后调用，导出的才是本地覆盖后的那一份。
    pub fn publish_to_dir(&self, dir: &Path) -> Result<AssetPublishReport, AssetDirError> {
        if self.has_unmodified_core_styles() {
            let mut collapsed = self.clone();
            collapsed.collapse_core_styles();
            return publish::publish(&collapsed.styles, &collapsed.scripts, dir);
        }
        publish::publish(&self.styles, &self.scripts, dir)
    }

    pub fn descriptors(&self) -> Vec<AssetDescriptor> {
        render::render_descriptors(&self.styles, &self.scripts)
    }

    /// 全部源 key 的集合；key 由源类型与内容哈希构成，head 据此判定哪些资产已导出。
    pub(crate) fn source_keys(&self) -> HashSet<String> {
        self.styles
            .iter()
            .map(|asset| asset.source.key())
            .chain(
                self.has_unmodified_core_styles()
                    .then(|| bundle::core_style_bundle().source.key()),
            )
            .chain(self.scripts.iter().map(|asset| asset.source.key()))
            .collect()
    }
}

/// asset URL 与 chunk 标识都带这个摘要，取值必须逐位稳定：`FnvHasher` 直接消费字节，不像 `Hash for [u8]` 那样掺入长度前缀，结果就是标准 FNV-1a 64，与平台和编译器版本无关。
pub fn content_hash(content: &str) -> u64 {
    let mut hasher = fnv::FnvHasher::default();
    std::hash::Hasher::write(&mut hasher, content.as_bytes());
    std::hash::Hasher::finish(&hasher)
}

/// 资产内容是 `'static`，地址与长度在进程内唯一且不会复用，摘要按它缓存：每次事件都要去重与渲染整组资产，逐次重算会把几百 KB 的 CSS 与 JS 各扫一遍。
pub(crate) fn static_content_hash(content: &'static str) -> u64 {
    static DIGESTS: OnceLock<RwLock<HashMap<(usize, usize), u64>>> = OnceLock::new();
    let digests = DIGESTS.get_or_init(Default::default);
    let id = (content.as_ptr() as usize, content.len());
    if let Some(hash) = digests
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
    {
        return *hash;
    }
    let hash = content_hash(content);
    digests
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id, hash);
    hash
}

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
                out.push(AssetDescriptor::Script {
                    key: item.dedup_key(),
                    source: AssetDescriptorSource::Remote {
                        url: Cow::Owned(src.clone()),
                    },
                    defer: *defer,
                    module: *is_module,
                    order: ScriptOrder::Application,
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

#[cfg(test)]
mod tests;
