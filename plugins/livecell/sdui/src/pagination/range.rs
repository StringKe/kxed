//! 页码序列的折叠算法，与 Mantine `usePagination` 同义：总页数放得下时全部列出，否则首尾各留
//! `boundaries` 页、当前页两侧各留 `siblings` 页，其余写成省略号。序列长度恒为
//! `2 * siblings + 2 * boundaries + 3`，翻页时按钮位置不跳动，省略号也从不只遮住一页。

/// 页码序列里的一项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageItem {
    Page(u32),
    Gap,
}

/// 按当前页、总页数与两侧保留数给出页码序列。`current` 被夹在 `1..=total` 以内，`total` 至少是 1。
pub fn page_items(current: u32, total: u32, siblings: u32, boundaries: u32) -> Vec<PageItem> {
    let total = total.max(1);
    let current = current.clamp(1, total);
    let slots = u64::from(siblings) * 2 + u64::from(boundaries) * 2 + 3;
    if u64::from(total) <= slots {
        return pages(1, total);
    }
    let slots = slots as u32;
    let left_edge = current <= boundaries + siblings + 2;
    let right_edge =
        u64::from(current) + u64::from(siblings) + u64::from(boundaries) + 1 >= u64::from(total);
    let head = pages(1, boundaries);
    let tail = pages(total - boundaries + 1, total);
    let mut items = Vec::with_capacity(slots as usize);
    if left_edge {
        items.extend(pages(1, slots - boundaries - 1));
        items.push(PageItem::Gap);
        items.extend(tail);
    } else if right_edge {
        items.extend(head);
        items.push(PageItem::Gap);
        items.extend(pages(total - (slots - boundaries - 2), total));
    } else {
        items.extend(head);
        items.push(PageItem::Gap);
        items.extend(pages(current - siblings, current + siblings));
        items.push(PageItem::Gap);
        items.extend(tail);
    }
    items
}

fn pages(first: u32, last: u32) -> Vec<PageItem> {
    (first..=last).map(PageItem::Page).collect()
}
