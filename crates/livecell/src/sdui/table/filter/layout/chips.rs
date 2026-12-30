//! 已生效筛选胶囊条：汇总基础/折叠筛选器与业务高级搜索表单中已生效的筛选，提供单项导航清除与一键清空。

use super::{FilterArea, filter_advanced_style};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};
use std::collections::BTreeSet;

struct Chip {
    label: String,
    value: String,
    clear_url: String,
    clear_aria: String,
}

/// 渲染已生效筛选胶囊条。`always_when_active` 为假时仅在存在折叠激活项或业务高级搜索表单时展示。
pub(crate) fn render(
    area: &FilterArea<'_>,
    always_when_active: bool,
    sink: &mut RenderSink<'_>,
) -> bool {
    if !area.active_chips {
        return false;
    }
    let clear_word = area.text(&area.texts.clear);
    let explicit_advanced = area.has_explicit_advanced();
    let mut has_folded_active = false;
    let mut chips = Vec::new();
    let mut seen_keys: BTreeSet<Vec<String>> = BTreeSet::new();
    if let Some(search) = &area.search {
        let term = area.state.query().search().trim();
        if area.state.has_active_search() {
            chips.push(Chip {
                clear_aria: format!("{clear_word} {}", search.label),
                label: search.label.clone(),
                value: term.to_owned(),
                clear_url: area.state.clear_search_url(),
            });
        }
    }
    for (index, filter) in area.filters.iter().enumerate() {
        let prepared = area.prepared(&**filter);
        let entries = filter.active_chips(&prepared);
        if entries.is_empty() {
            continue;
        }
        seen_keys.insert(filter.keys());
        let folded = if explicit_advanced {
            filter.is_advanced()
        } else {
            index >= area.visible
        };
        has_folded_active |= folded;
        for (label, value, clear_url) in entries {
            chips.push(Chip {
                clear_aria: format!("{clear_word} {label}"),
                label,
                value,
                clear_url,
            });
        }
    }
    let mut has_advanced_active = false;
    if let Some(search) = area.advanced_search {
        for filter in search.all_filters() {
            if !seen_keys.insert(filter.keys()) {
                continue;
            }
            let prepared = area.prepared(filter);
            let entries = filter.active_chips(&prepared);
            if entries.is_empty() {
                continue;
            }
            has_advanced_active = true;
            for (label, value, clear_url) in entries {
                chips.push(Chip {
                    clear_aria: format!("{clear_word} {label}"),
                    label,
                    value,
                    clear_url,
                });
            }
        }
    }
    if chips.is_empty() {
        return false;
    }
    if !always_when_active && !has_folded_active && !has_advanced_active {
        return false;
    }
    push_style(sink, filter_advanced_style());
    let region_label = area.text(&area.texts.label);
    let clear_all_label = area.text(&area.texts.clear_all);
    let clear_all_url = area.state.clear_all_filters_url();
    sink.render(crate::view! {
        <div class="kxed-filter-chips" role="region" aria-label={&region_label}>
            @for (idx, chip) in chips.iter().enumerate() key=idx {
                {render_chip(chip)}
            }
            <a class="kxed-filter-chips-clear" href={&clear_all_url} data-livecell-navigate="">
                {&clear_all_label}
            </a>
        </div>
    });
    true
}

fn render_chip(chip: &Chip) -> impl crate::View + '_ {
    let clear = crate::sdui::close_link(
        &chip.clear_aria,
        crate::sdui::Size::Xs,
        crate::sdui::CloseVariant::Subtle,
        AttrBag::new()
            .class("kxed-filter-chip-clear")
            .attr("href", &chip.clear_url)
            .data("livecell-navigate", ""),
    );
    crate::view! {
        <span class="kxed-filter-chip">
            <span class="kxed-filter-chip-label">{&chip.label}</span>
            <span class="kxed-filter-chip-value">{&chip.value}</span>
            {clear}
        </span>
    }
}
