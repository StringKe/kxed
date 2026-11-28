use crate::sdui::pagination::{page_items, PageItem};

fn sequence(current: u32, total: u32, siblings: u32, boundaries: u32) -> String {
    page_items(current, total, siblings, boundaries)
        .into_iter()
        .map(|item| match item {
            PageItem::Page(page) => page.to_string(),
            PageItem::Gap => "...".to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn short_ranges_list_every_page() {
    assert_eq!(sequence(1, 1, 1, 1), "1");
    assert_eq!(sequence(3, 7, 1, 1), "1 2 3 4 5 6 7");
    assert_eq!(sequence(0, 0, 1, 1), "1");
}

#[test]
fn long_ranges_fold_into_a_fixed_number_of_slots() {
    assert_eq!(sequence(1, 10, 1, 1), "1 2 3 4 5 ... 10");
    assert_eq!(sequence(4, 10, 1, 1), "1 2 3 4 5 ... 10");
    assert_eq!(sequence(5, 10, 1, 1), "1 ... 4 5 6 ... 10");
    assert_eq!(sequence(7, 10, 1, 1), "1 ... 6 7 8 9 10");
    assert_eq!(sequence(10, 10, 1, 1), "1 ... 6 7 8 9 10");
    for current in 1..=10 {
        assert_eq!(page_items(current, 10, 1, 1).len(), 7, "page {current}");
    }
}

#[test]
fn siblings_and_boundaries_are_configurable() {
    assert_eq!(sequence(10, 20, 2, 2), "1 2 ... 8 9 10 11 12 ... 19 20");
    assert_eq!(sequence(5, 10, 1, 0), "... 4 5 6 ...");
    assert_eq!(sequence(1, 10, 0, 1), "1 2 3 ... 10");
    assert_eq!(sequence(50, 100, 0, 0), "... 50 ...");
}

#[test]
fn an_ellipsis_never_hides_a_single_page() {
    for total in 1..=30 {
        for current in 1..=total {
            let items = page_items(current, total, 1, 1);
            let mut previous = 0;
            for (index, item) in items.iter().enumerate() {
                match item {
                    PageItem::Page(page) => previous = *page,
                    PageItem::Gap => {
                        let PageItem::Page(next) = items[index + 1] else {
                            panic!("two gaps in a row: {items:?}");
                        };
                        assert!(next - previous > 2, "{current}/{total}: {items:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn out_of_range_current_pages_are_clamped() {
    assert_eq!(sequence(99, 10, 1, 1), "1 ... 6 7 8 9 10");
    assert_eq!(sequence(0, 10, 1, 1), "1 2 3 4 5 ... 10");
}
