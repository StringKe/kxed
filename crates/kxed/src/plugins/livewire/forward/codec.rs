//! wire JSON 与 engine 类型之间的换算：Effect 按 kind 标签重建，资产按描述符
//! 在接收节点重建出与发送侧逐字节相同的 source key。

use super::wire::ForwardWireError;
use crate::runtime::metrics::livewire::LivewireMetrics;

/// Effect 的 wire 形状是 kind 标签的扁平 map（engine 侧自定义 Serialize）。
/// 接收侧按标签重建 Effect：保留字标签对应既有变体，其余按 Custom 处理。
pub(crate) fn effect_to_value(
    effect: &kxed_livewire::Effect,
) -> Result<serde_json::Value, ForwardWireError> {
    serde_json::to_value(effect).map_err(|_| ForwardWireError::Payload)
}

pub(crate) fn effect_from_value(
    value: serde_json::Value,
) -> Result<kxed_livewire::Effect, ForwardWireError> {
    use kxed_livewire::Effect;
    let object = match value {
        serde_json::Value::Object(object) => object,
        _ => return Err(ForwardWireError::Payload),
    };
    let kind = object
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .ok_or(ForwardWireError::Payload)?
        .to_string();
    let field = |name: &str| object.get(name).cloned().ok_or(ForwardWireError::Payload);
    Ok(match kind.as_str() {
        "morph" => Effect::Morph {
            target: serde_json::from_value(field("target")?)
                .map_err(|_| ForwardWireError::Payload)?,
            html: serde_json::from_value(field("html")?).map_err(|_| ForwardWireError::Payload)?,
        },
        "redirect" => Effect::Redirect {
            url: serde_json::from_value(field("url")?).map_err(|_| ForwardWireError::Payload)?,
        },
        "navigate" => Effect::Navigate {
            url: serde_json::from_value(field("url")?).map_err(|_| ForwardWireError::Payload)?,
        },
        "validation" => Effect::Validation {
            errors: field("errors")?,
        },
        "event" => Effect::Event {
            name: serde_json::from_value(field("name")?).map_err(|_| ForwardWireError::Payload)?,
            payload: field("payload")?,
        },
        "remount" => Effect::Remount {
            reason: serde_json::from_value(field("reason")?)
                .map_err(|_| ForwardWireError::Payload)?,
        },
        _ => Effect::Custom {
            kind,
            payload: field("payload")?,
        },
    })
}

/// 按描述符在接收节点重建 engine 的 Assets。浏览器按 key 去重已应用的资产，
/// 重建必须复现与发送侧逐字节相同的 source key，否则同一 script 会被二次执行；
/// File 源的内容由本机注册表按内容哈希校验取出，本机注册表没有的资产只能丢弃。
pub(crate) fn assets_from_descriptors(
    runtime: &kxed_livewire::LivewireRuntime,
    descriptors: &[kxed_livewire::AssetDescriptor],
    metrics: &LivewireMetrics,
) -> kxed_livewire::Assets {
    use kxed_livewire::{AssetDescriptor, Script, Style};
    let mut assets = kxed_livewire::Assets::default();
    for descriptor in descriptors {
        match descriptor {
            AssetDescriptor::Style { key, source } => match rebuild_source(runtime, key, source) {
                Some(source) => assets = assets.styles([Style { source }]),
                None => report_dropped(key, source, metrics),
            },
            AssetDescriptor::Script {
                key,
                source,
                defer,
                module,
                order,
            } => match rebuild_source(runtime, key, source) {
                Some(source) => {
                    assets = assets.scripts([Script {
                        source,
                        defer: *defer,
                        module: *module,
                        order: *order,
                    }])
                }
                None => report_dropped(key, source, metrics),
            },
        }
    }
    assets
}

/// 丢弃是静默的功能降级：morph 照常投递，页面却少了它依赖的样式或脚本。
/// 日志给出资产 key 与逻辑路径用于定位，计数器让这类降级在 /metrics 上可告警。
fn report_dropped(
    key: &str,
    source: &kxed_livewire::AssetDescriptorSource,
    metrics: &LivewireMetrics,
) {
    metrics.record_asset_dropped();
    let logical = match source {
        kxed_livewire::AssetDescriptorSource::File { url } => url.as_str(),
        _ => "",
    };
    tracing::warn!(
        target: "kxed::livewire",
        asset = %key,
        logical_path = %logical,
        "relayed livewire asset is missing from the local registry and was dropped"
    );
}

fn rebuild_source(
    runtime: &kxed_livewire::LivewireRuntime,
    key: &str,
    source: &kxed_livewire::AssetDescriptorSource,
) -> Option<kxed_livewire::AssetSource> {
    use kxed_livewire::{AssetDescriptorSource, AssetSource};
    match source {
        AssetDescriptorSource::File { url } => {
            let request_path = url.strip_prefix("assets/").unwrap_or(url);
            let content = runtime.asset(request_path)?;
            // logical_path 从描述符 key 还原（file:{path}:{hash}），保证重建的
            // source key 与发送侧完全一致；同值字符串经 intern 只泄漏一次。
            let file_key = key.split_once(':').map(|(_, rest)| rest)?;
            let (path, _) = file_key.strip_prefix("file:")?.rsplit_once(':')?;
            Some(AssetSource::File {
                logical_path: intern_string(path),
                content,
            })
        }
        AssetDescriptorSource::Inline { content } => {
            Some(AssetSource::Inline(intern_string(content)))
        }
        AssetDescriptorSource::Remote { url } => Some(AssetSource::Remote(intern_string(url))),
    }
}

fn intern_string(value: &str) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static INTERNED: OnceLock<Mutex<HashMap<Box<str>, &'static str>>> = OnceLock::new();
    let interned = INTERNED.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = interned.lock().expect("Livewire asset string interner");
    guard.get(value).copied().unwrap_or_else(|| {
        let leaked: &'static str = Box::leak(value.to_string().into_boxed_str());
        guard.insert(Box::from(value), leaked);
        leaked
    })
}
