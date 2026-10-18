//! 折叠侧栏的首字徽记。折叠后整列条目挤在同一列，「订单」与「订单统计」都只剩「订」就分不出来，
//! 所以在整棵可见树里比较没有图标的标签：首字不重复时取首字，重复时补一个能区分的字。

use super::resolved::{ResolvedItem, ResolvedNavigation};
use crate::schema::ClosureCtx;
use std::collections::{BTreeSet, HashMap};

pub(super) struct Initials(HashMap<String, String>);

impl Initials {
    pub(super) fn collect(navigation: &ResolvedNavigation, ctx: &ClosureCtx<'_>) -> Self {
        let mut labels = BTreeSet::new();
        for group in navigation
            .groups()
            .iter()
            .filter(|group| group.visible.get(ctx))
        {
            if group.icon.is_none() {
                labels.extend(group.label_text(ctx));
            }
            collect_items(&group.items, ctx, &mut labels);
        }
        let labels: Vec<Vec<char>> = labels
            .iter()
            .map(|label| label.trim().chars().collect())
            .filter(|chars: &Vec<char>| !chars.is_empty())
            .collect();
        Self(
            labels
                .iter()
                .map(|label| (label.iter().collect(), mark(label, &labels)))
                .collect(),
        )
    }

    /// 标签不在收集范围里（例如不可见）时退回首字。
    pub(super) fn of(&self, label: &str) -> Option<String> {
        let label = label.trim();
        self.0
            .get(label)
            .cloned()
            .or_else(|| label.chars().next().map(upper))
    }
}

fn collect_items(items: &[ResolvedItem], ctx: &ClosureCtx<'_>, labels: &mut BTreeSet<String>) {
    for item in items.iter().filter(|item| item.is_visible(ctx)) {
        if item.icon.is_none() {
            labels.insert(item.label_text(ctx));
        }
        collect_items(item.children(), ctx, labels);
    }
}

/// 与同首字的其他标签比较：取最长公共前缀之后的第一个非空白字；本身是别人的前缀时取第二个字。
/// 「订单」与「订单统计」得到「订单」与「订统」，「Orders」与「Overview」得到「Or」与「Ov」。
fn mark(label: &[char], labels: &[Vec<char>]) -> String {
    let first = upper(label[0]);
    let shared = labels
        .iter()
        .filter(|other| other.as_slice() != label && other[0] == label[0])
        .map(|other| common_prefix(label, other))
        .max();
    let Some(shared) = shared else {
        return first;
    };
    let second = label[shared.max(1)..]
        .iter()
        .chain(&label[1..])
        .find(|character| !character.is_whitespace());
    match second {
        Some(second) => format!("{first}{second}"),
        None => first,
    }
}

fn common_prefix(left: &[char], right: &[char]) -> usize {
    left.iter()
        .zip(right)
        .take_while(|(left, right)| left == right)
        .count()
}

fn upper(character: char) -> String {
    character.to_uppercase().collect()
}

#[cfg(test)]
mod tests {
    use super::mark;

    fn marks(labels: &[&str]) -> Vec<String> {
        let labels: Vec<Vec<char>> = labels.iter().map(|label| label.chars().collect()).collect();
        labels.iter().map(|label| mark(label, &labels)).collect()
    }

    #[test]
    fn labels_sharing_a_first_character_get_a_second_one_that_tells_them_apart() {
        assert_eq!(marks(&["订单", "订单统计", "客户"]), ["订单", "订统", "客"]);
        assert_eq!(marks(&["Orders", "Overview", "users"]), ["Or", "Ov", "U"]);
        assert_eq!(marks(&["Team A", "Team B"]), ["TA", "TB"]);
        assert_eq!(marks(&["Order", "Order list"]), ["Or", "Ol"]);
    }
}
