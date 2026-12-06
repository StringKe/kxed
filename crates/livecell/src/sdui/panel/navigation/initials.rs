//! 折叠侧栏的首字徽记。折叠后整列条目挤在同一列，「订单」与「订单统计」都只剩「订」就分不出来，所以在整棵可见树里比较没有图标的标签：首字不重复时取首字，重复时逐字补到能区分为止。

use super::resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
use crate::sdui::schema::ClosureCtx;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// 徽记最多几个字，折叠列放不下更长的；到上限仍分不出时改成首字加序号。
const MARK_LIMIT: usize = 3;

pub(super) struct Initials(HashMap<String, String>);

impl Initials {
    pub(super) fn collect(navigation: &ResolvedNavigation, ctx: &ClosureCtx<'_>) -> Self {
        let mut labels = BTreeSet::new();
        for group in navigation.groups() {
            collect_group(group, ctx, &mut labels);
        }
        let labels: Vec<Vec<char>> = labels
            .iter()
            .map(|label| label.trim())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|label| label.chars().collect())
            .filter(|chars: &Vec<char>| !chars.is_empty())
            .collect();
        Self(
            labels
                .iter()
                .map(|label| label.iter().collect())
                .zip(marks(&labels))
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

fn collect_group(group: &ResolvedGroup, ctx: &ClosureCtx<'_>, labels: &mut BTreeSet<String>) {
    if !group.visible.get(ctx) {
        return;
    }
    collect_items(&group.items, ctx, labels);
    for subgroup in &group.groups {
        collect_group(subgroup, ctx, labels);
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

/// 与 `labels` 同序的徽记。比较按大写折叠，「orders」与「Overview」算同首字；仍重复的那几个逐字加长，到 `MARK_LIMIT` 还重复（例如只差大小写）时改成首字加序号。
fn marks(labels: &[Vec<char>]) -> Vec<String> {
    let folded: Vec<Vec<char>> = labels
        .iter()
        .map(|label| label.iter().map(|&character| fold(character)).collect())
        .collect();
    let orders: Vec<Vec<usize>> = (0..labels.len())
        .map(|index| order(index, &folded))
        .collect();
    let key = |index: usize, length: usize| -> String {
        orders[index]
            .iter()
            .take(length)
            .map(|&position| folded[index][position])
            .collect()
    };
    let mut lengths = vec![1; labels.len()];
    for length in 2..=MARK_LIMIT {
        let keys: Vec<String> = (0..labels.len())
            .map(|index| key(index, lengths[index]))
            .collect();
        for index in colliding(&keys) {
            lengths[index] = length;
        }
    }
    let keys: Vec<String> = (0..labels.len())
        .map(|index| key(index, lengths[index]))
        .collect();
    let mut marks: Vec<String> = (0..labels.len())
        .map(|index| {
            let mut positions = orders[index].iter().take(lengths[index]);
            let first = positions
                .next()
                .map_or_else(String::new, |&position| upper(labels[index][position]));
            positions.fold(first, |mut mark, &position| {
                mark.push(labels[index][position]);
                mark
            })
        })
        .collect();
    let mut ordinals: BTreeMap<&str, usize> = BTreeMap::new();
    for index in colliding(&keys) {
        let ordinal = ordinals.entry(keys[index].as_str()).or_default();
        *ordinal += 1;
        marks[index] = format!("{}{ordinal}", upper(labels[index][0]));
    }
    marks
}

/// 取字的位置顺序：首字，再是与同首字标签分开的位置，离得最近的亲戚（公共前缀最长）先取，最后按原文顺序补齐。
/// 空白不取，落在空白上的位置顺延到下一个非空白字。
fn order(index: usize, folded: &[Vec<char>]) -> Vec<usize> {
    let label = &folded[index];
    let mut distinguishing: Vec<usize> = folded
        .iter()
        .enumerate()
        .filter(|(other, chars)| *other != index && chars[0] == label[0])
        .map(|(_, chars)| common_prefix(label, chars))
        .filter(|&shared| shared < label.len())
        .collect();
    distinguishing.sort_unstable_by(|left, right| right.cmp(left));
    let mut order = vec![0];
    for start in distinguishing.into_iter().chain(1..label.len()) {
        let next = (start.max(1)..label.len())
            .find(|&position| !label[position].is_whitespace() && !order.contains(&position));
        if let Some(position) = next {
            order.push(position);
        }
    }
    order
}

/// 出现不止一次的 key 的下标，按下标升序。
fn colliding(keys: &[String]) -> Vec<usize> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for key in keys {
        *counts.entry(key.as_str()).or_default() += 1;
    }
    (0..keys.len())
        .filter(|&index| counts[keys[index].as_str()] > 1)
        .collect()
}

fn common_prefix(left: &[char], right: &[char]) -> usize {
    left.iter()
        .zip(right)
        .take_while(|(left, right)| left == right)
        .count()
}

/// 逐位比较要求一对一的折叠，大写展开成多个字符时（`ß`）只取第一个。
fn fold(character: char) -> char {
    character.to_uppercase().next().unwrap_or(character)
}

fn upper(character: char) -> String {
    character.to_uppercase().collect()
}

#[cfg(test)]
mod tests {
    use super::marks;

    fn of(labels: &[&str]) -> Vec<String> {
        let labels: Vec<Vec<char>> = labels.iter().map(|label| label.chars().collect()).collect();
        marks(&labels)
    }

    #[test]
    fn labels_sharing_a_first_character_get_a_second_one_that_tells_them_apart() {
        assert_eq!(of(&["订单", "订单统计", "客户"]), ["订单", "订统", "客"]);
        assert_eq!(of(&["Orders", "Overview", "users"]), ["Or", "Ov", "U"]);
        assert_eq!(of(&["Team A", "Team B"]), ["TA", "TB"]);
        assert_eq!(of(&["Order", "Order list"]), ["Or", "Ol"]);
    }

    #[test]
    fn first_characters_compare_without_case() {
        assert_eq!(of(&["Overview", "orders"]), ["Ov", "Or"]);
    }

    #[test]
    fn labels_nested_as_prefixes_of_each_other_stay_distinct() {
        assert_eq!(
            of(&["订单", "订单统计", "订单统计表"]),
            ["订单", "订统", "订表"]
        );
        assert_eq!(of(&["A", "AB", "ABC", "ABCD"]), ["A", "AB", "AC", "AD"]);
    }

    #[test]
    fn labels_that_differ_only_in_case_fall_back_to_ordinals() {
        assert_eq!(of(&["Orders", "orders", "Users"]), ["O1", "O2", "U"]);
    }
}
