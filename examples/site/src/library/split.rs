//! 拆成子页的文档：每个标题 id 落在哪一页。

use super::links::{Anchors, Linker, Routes};
use super::nav::Entry;
use super::render::{self, PartNames};
use std::collections::{HashMap, HashSet};

/// 每篇文档（仓库路径）里登记过地址短名的子页。
pub type DocPartNames = HashMap<String, PartNames>;

/// 这篇文档登记过的子页短名，没有登记时为空表。
pub(super) fn names_of<'a>(names: &'a DocPartNames, path: &str) -> &'a PartNames {
    static NONE: std::sync::LazyLock<PartNames> = std::sync::LazyLock::new(PartNames::new);
    names.get(path).unwrap_or(&NONE)
}

/// 先不带锚点渲染一遍，得到拆成子页的文档里每个标题落在哪一页；最终页面带着这张表改写链接。
pub(super) fn anchors(
    entries: &[Entry<'_>],
    sources: &HashMap<String, String>,
    routes: &Routes,
    generated: &HashSet<String>,
    repository: &str,
    names: &DocPartNames,
) -> Anchors {
    let none = Anchors::new();
    let linker = Linker {
        routes,
        generated,
        repository,
        anchors: &none,
    };
    let mut anchors = Anchors::new();
    for entry in entries {
        let route = entry.route.clone();
        let rendered = render::render(
            entry.path,
            &route,
            &sources[entry.path],
            &linker,
            names_of(names, entry.path),
        );
        if rendered.parts.is_empty() {
            continue;
        }
        let mut ids: HashMap<String, String> = rendered
            .head
            .ids
            .into_iter()
            .map(|id| (id, route.clone()))
            .collect();
        for part in rendered.parts {
            let part_route = format!("{route}/{}", part.slug);
            ids.extend(
                part.chunk
                    .ids
                    .into_iter()
                    .map(|id| (id, part_route.clone())),
            );
        }
        anchors.insert(entry.path.to_owned(), ids);
    }
    anchors
}
