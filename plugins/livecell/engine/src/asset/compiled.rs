//! 编译期资产表。`style!` 与 `script!` 展开时经 inventory 登记，每个节点启动即可按
//! `<hash>/<public path>` 解析链接进 binary 的任意 crate 的 file 资产、按 URL 认出 remote 资产，
//! 与哪个节点先渲染出它无关。

use super::{content_hash, AssetSource};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

#[doc(hidden)]
pub struct CompiledAsset {
    pub logical_path: &'static str,
    pub content: &'static str,
}

#[doc(hidden)]
pub struct CompiledRemote {
    pub url: &'static str,
}

inventory::collect!(CompiledAsset);
inventory::collect!(CompiledRemote);

type CompiledTable = HashMap<(u64, &'static str), &'static CompiledAsset>;

/// 不同 crate 可以有同名逻辑路径（如各自的 `assets/notification.css`），只按带 hash 的请求查找。
pub(crate) fn resolve(request_path: &str) -> Option<&'static str> {
    resolve_source(request_path).map(AssetSource::content)
}

pub(crate) fn resolve_source(request_path: &str) -> Option<AssetSource> {
    let (hash, public_path) = request_path.split_once('/')?;
    if hash.len() != 16 {
        return None;
    }
    let hash = u64::from_str_radix(hash, 16).ok()?;
    table()
        .get(&(hash, public_path))
        .map(|asset| AssetSource::File {
            logical_path: asset.logical_path,
            content: asset.content,
        })
}

pub(crate) fn resolve_remote(url: &str) -> Option<&'static str> {
    static REMOTES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    REMOTES
        .get_or_init(|| {
            inventory::iter::<CompiledRemote>
                .into_iter()
                .map(|remote| remote.url)
                .collect()
        })
        .get(url)
        .copied()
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
                ((content_hash(asset.content), public_path), asset)
            })
            .collect()
    })
}
