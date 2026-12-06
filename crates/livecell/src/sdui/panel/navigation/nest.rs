//! 导航条目的 `parent` 重建与 `sort` 稳定排序。

use super::item::NavigationItem;

/// 按 `parent` 重新嵌套，与声明顺序无关：先为每条算出父条目，再从根往下挂。
/// 目标 key 不存在或父子成环时条目留在顶层，拼错一个 key 只该丢掉层级，不该让整条菜单从侧栏消失。
pub(super) fn nest(items: &[NavigationItem]) -> Vec<NavigationItem> {
    let parents = parent_indexes(items);
    (0..items.len())
        .filter(|index| parents[*index].is_none())
        .map(|index| build(index, items, &parents))
        .collect()
}

pub(super) fn sorted(mut items: Vec<NavigationItem>) -> Vec<NavigationItem> {
    items.sort_by_key(|item| item.sort);
    items
        .into_iter()
        .map(|mut item| {
            item.children = sorted(std::mem::take(&mut item.children));
            item
        })
        .collect()
}

/// 每条声明挂在哪条声明的子树下。父 key 落在自己子树里或沿父链绕回自己都算成环。
fn parent_indexes(items: &[NavigationItem]) -> Vec<Option<usize>> {
    let declared: Vec<Option<usize>> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let key = item.parent.as_deref()?;
            items
                .iter()
                .position(|owner| contains_key(owner, key))
                .filter(|owner| *owner != index)
        })
        .collect();
    (0..items.len())
        .map(|start| {
            let mut cursor = declared[start];
            for _ in 0..items.len() {
                match cursor {
                    Some(index) if index == start => return None,
                    Some(index) => cursor = declared[index],
                    None => break,
                }
            }
            declared[start]
        })
        .collect()
}

/// 子条目按声明顺序挂到父条目子树里 key 相符的节点下，同权重的兄弟因此保持声明顺序。
fn build(index: usize, items: &[NavigationItem], parents: &[Option<usize>]) -> NavigationItem {
    let mut node = items[index].clone();
    for (child, parent) in parents.iter().enumerate() {
        if *parent != Some(index) {
            continue;
        }
        let key = items[child].parent.clone().unwrap_or_default();
        let subtree = build(child, items, parents);
        if let Err(orphan) = attach(std::slice::from_mut(&mut node), &key, subtree) {
            node.children.push(*orphan);
        }
    }
    node
}

fn contains_key(item: &NavigationItem, key: &str) -> bool {
    item.key == key || item.children.iter().any(|child| contains_key(child, key))
}

/// 挂不上时把条目原样交还给调用方，因此 `Err` 载荷装箱：`NavigationItem` 很大，直接放进 `Result` 会让每层递归的返回值都按它对齐。
fn attach(
    items: &mut [NavigationItem],
    parent: &str,
    child: NavigationItem,
) -> Result<(), Box<NavigationItem>> {
    if let Some(target) = items.iter_mut().find(|item| item.key == parent) {
        target.children.push(child);
        return Ok(());
    }
    let mut carried = child;
    for item in items.iter_mut() {
        match attach(&mut item.children, parent, carried) {
            Ok(()) => return Ok(()),
            Err(returned) => carried = *returned,
        }
    }
    Err(Box::new(carried))
}
