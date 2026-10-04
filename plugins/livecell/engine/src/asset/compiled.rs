//! 编译期 file 资产表。`style!(file:)` 与 `script!(file:)` 展开时经 inventory 登记，
//! 每个节点启动即可按 `<hash>/<public path>` 解析链接进 binary 的任意 crate 的 file 资产，
//! 与哪个节点先渲染出它无关。

use super::content_hash;
use std::collections::HashMap;
use std::sync::OnceLock;

#[doc(hidden)]
pub struct CompiledAsset {
    pub logical_path: &'static str,
    pub content: &'static str,
}

inventory::collect!(CompiledAsset);

type CompiledTable = HashMap<(u64, &'static str), &'static str>;

/// 不同 crate 可以有同名逻辑路径（如各自的 `assets/notification.css`），只按带 hash 的请求查找。
pub(crate) fn resolve(request_path: &str) -> Option<&'static str> {
    let (hash, public_path) = request_path.split_once('/')?;
    if hash.len() != 16 {
        return None;
    }
    let hash = u64::from_str_radix(hash, 16).ok()?;
    table().get(&(hash, public_path)).copied()
}

fn table() -> &'static CompiledTable {
    static TABLE: OnceLock<CompiledTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        inventory::iter::<CompiledAsset>
            .into_iter()
            .map(|asset| {
                let public_path = asset
                    .logical_path
                    .strip_prefix("assets/")
                    .unwrap_or(asset.logical_path);
                ((content_hash(asset.content), public_path), asset.content)
            })
            .collect()
    })
}
