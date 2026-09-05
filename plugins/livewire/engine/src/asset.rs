use crate::HeadTag;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;

mod render;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetSource {
    File {
        logical_path: &'static str,
        content: &'static str,
    },
    Inline(&'static str),
    Remote(&'static str),
}

impl AssetSource {
    pub fn content(self) -> &'static str {
        match self {
            Self::File { content, .. } | Self::Inline(content) | Self::Remote(content) => content,
        }
    }

    pub(super) fn key(self) -> String {
        match self {
            Self::File {
                logical_path,
                content,
            } => format!("file:{logical_path}:{:016x}", content_hash(content)),
            Self::Inline(content) => format!("inline:{:016x}", content_hash(content)),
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
    Inline { content: Cow<'static, str> },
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
    pub fn defer(mut self, defer: bool) -> Self {
        self.defer = defer;
        self
    }

    pub fn module(mut self, module: bool) -> Self {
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
    pub fn livewire() -> Self {
        Self {
            styles: vec![
                crate::style!(file: "assets/livewire.css"),
                crate::style!(file: "assets/components.css"),
                crate::style!(file: "assets/collections.css"),
                crate::style!(file: "assets/tables.css"),
                crate::style!(file: "assets/infolist.css"),
                crate::style!(file: "assets/widget.css"),
                crate::style!(file: "assets/uploads.css"),
                crate::style!(file: "assets/actions.css"),
                crate::style!(file: "assets/notification.css"),
                crate::style!(file: "assets/color.css"),
                crate::style!(file: "assets/layout.css"),
                crate::style!(file: "assets/slots.css"),
                crate::style!(file: "assets/table-tools.css"),
            ],
            scripts: vec![
                crate::script!(file: "assets/vendor/alpine-morph.min.js").before_alpine(),
                crate::script!(file: "assets/vendor/alpine.min.js").alpine_core(),
                crate::script!(file: "assets/runtime.js"),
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

    pub fn extend(&mut self, other: &Self) {
        let mut style_keys: HashSet<_> =
            self.styles.iter().map(|asset| asset.source.key()).collect();
        self.styles.extend(
            other
                .styles
                .iter()
                .copied()
                .filter(|asset| style_keys.insert(asset.source.key())),
        );
        let mut script_keys: HashSet<_> = self
            .scripts
            .iter()
            .map(|asset| asset.source.key())
            .collect();
        self.scripts.extend(
            other
                .scripts
                .iter()
                .copied()
                .filter(|asset| script_keys.insert(asset.source.key())),
        );
    }

    pub fn file(&self, request_path: &str) -> Option<&'static str> {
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
            .chain(self.scripts.iter().map(|asset| asset.source))
            .find_map(|source| match source {
                AssetSource::File {
                    logical_path: candidate,
                    content,
                } if (candidate == logical_path
                    || candidate.strip_prefix("assets/") == Some(logical_path))
                    && expected_hash.is_none_or(|hash| hash == content_hash(content)) =>
                {
                    Some(content)
                }
                _ => None,
            })
    }

    pub fn head_tags(&self, endpoint: &str) -> Vec<HeadTag> {
        render::render_assets(endpoint, &self.styles, &self.scripts)
    }

    pub fn descriptors(&self) -> Vec<AssetDescriptor> {
        render::render_descriptors(&self.styles, &self.scripts)
    }

    /// 全部源 key 的集合；key 由源类型与内容哈希构成，作为预热集合与降级判定的键。
    pub(crate) fn source_keys(&self) -> HashSet<String> {
        self.styles
            .iter()
            .map(|asset| asset.source.key())
            .chain(self.scripts.iter().map(|asset| asset.source.key()))
            .collect()
    }

    /// 把不在预热集合内的 File 源改写为 Inline：渲染期才出现的 file 资产只登记在
    /// 创建它的节点注册表里，其他节点 GET /assets 无法命中；Inline 源由浏览器
    /// 直接内联应用，且 registry 对 style 与 script 都完整支持。
    pub(crate) fn downgrade_unprewarmed(&mut self, prewarmed: &HashSet<String>) {
        for style in &mut self.styles {
            downgrade_unprewarmed_source(&mut style.source, prewarmed);
        }
        for script in &mut self.scripts {
            downgrade_unprewarmed_source(&mut script.source, prewarmed);
        }
    }
}

fn downgrade_unprewarmed_source(source: &mut AssetSource, prewarmed: &HashSet<String>) {
    if !matches!(source, AssetSource::File { .. }) || prewarmed.contains(&source.key()) {
        return;
    }
    if let AssetSource::File { content, .. } = source {
        *source = AssetSource::Inline(content);
    }
}

/// asset URL 与 chunk 标识都带这个摘要，取值必须逐位稳定：`FnvHasher` 直接消费字节，
/// 不像 `Hash for [u8]` 那样掺入长度前缀，因此与既有 FNV-1a 64 取值一致。
pub fn content_hash(content: &str) -> u64 {
    let mut hasher = fnv::FnvHasher::default();
    std::hash::Hasher::write(&mut hasher, content.as_bytes());
    std::hash::Hasher::finish(&hasher)
}

#[macro_export]
macro_rules! style {
    (file: $path:literal) => {
        $crate::Style {
            source: $crate::AssetSource::File {
                logical_path: $path,
                content: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)),
            },
        }
    };
    (inline: $content:literal) => {
        $crate::Style {
            source: $crate::AssetSource::Inline($content),
        }
    };
    (remote: $url:literal) => {
        $crate::Style {
            source: $crate::AssetSource::Remote($url),
        }
    };
}

#[macro_export]
macro_rules! script {
    (file: $path:literal) => {
        $crate::Script {
            source: $crate::AssetSource::File {
                logical_path: $path,
                content: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)),
            },
            defer: true,
            module: false,
            order: $crate::ScriptOrder::Application,
        }
    };
    (inline: $content:literal) => {
        $crate::Script {
            source: $crate::AssetSource::Inline($content),
            defer: true,
            module: false,
            order: $crate::ScriptOrder::Application,
        }
    };
    (remote: $url:literal) => {
        $crate::Script {
            source: $crate::AssetSource::Remote($url),
            defer: true,
            module: false,
            order: $crate::ScriptOrder::Application,
        }
    };
}

#[cfg(test)]
#[path = "asset/tests.rs"]
mod tests;
