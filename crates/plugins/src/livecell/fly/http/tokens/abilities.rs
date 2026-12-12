use crate::livecell::fly::http::words::Words;
use kxed_livecell::fly::account::AbilityOption;
use kxed_livecell::RenderSink;
use std::collections::BTreeSet;

pub(super) fn render_abilities_block(
    words: &Words,
    catalog: &[AbilityOption],
    impersonating: bool,
    selected: &BTreeSet<String>,
    sink: &mut RenderSink<'_>,
) {
    let t = |key: &str| words.t(key);
    if catalog.is_empty() {
        let hint = t("fly-api-tokens-abilities-full-hint");
        sink.render(kxed_view::view! {
            <p class="kxed-account-note">{hint.as_str()}</p>
        });
        return;
    }
    let select_all_label = t("fly-api-tokens-select-all");
    let select_all_str = select_all_label.as_str();
    let deselect_all_label = t("fly-api-tokens-deselect-all");
    let deselect_all_str = deselect_all_label.as_str();
    let other_group_label = t("fly-api-tokens-other-group");
    let legend_text = t("fly-api-tokens-abilities");
    let optional_hint = t("fly-api-tokens-abilities-optional-hint");
    let has_groups = catalog.iter().any(|a| a.group.is_some());

    if has_groups {
        type AbilityGroup<'a> = (Option<&'a str>, Vec<(usize, &'a AbilityOption)>);
        let mut groups: Vec<AbilityGroup<'_>> = Vec::new();
        for (index, ability) in catalog.iter().enumerate() {
            let key = ability.group.as_deref();
            if let Some((_, items)) = groups.iter_mut().find(|(k, _)| *k == key) {
                items.push((index, ability));
            } else {
                groups.push((key, vec![(index, ability)]));
            }
        }
        let other_group_str = other_group_label.as_str();
        let groups_view = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
            for (group_name, items) in &groups {
                let title = group_name.unwrap_or(other_group_str);
                let all_selected =
                    !items.is_empty() && items.iter().all(|(_, a)| selected.contains(&a.code));
                let toggle = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                    render_toggle(
                        all_selected,
                        select_all_str,
                        deselect_all_str,
                        impersonating,
                        sink,
                    );
                });
                let grid_items = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                    for (index, ability) in items {
                        render_ability(*index, ability, selected, impersonating, sink);
                    }
                });
                sink.render(kxed_view::view! {
                    <div class="kxed-fly-pat-ability-group">
                        <div class="kxed-fly-pat-ability-group-header">
                            <span class="kxed-fly-pat-ability-group-title">{title}</span>
                            {toggle}
                        </div>
                        <div class="kxed-fly-pat-ability-grid">{grid_items}</div>
                    </div>
                });
            }
        });
        sink.render(kxed_view::view! {
            <fieldset class="kxed-fly-pat-abilities">
                <legend>{legend_text.as_str()}</legend>
                <p class="kxed-account-note">{optional_hint.as_str()}</p>
                <div class="kxed-fly-pat-ability-groups">{groups_view}</div>
            </fieldset>
        });
    } else {
        let all_selected =
            !catalog.is_empty() && catalog.iter().all(|a| selected.contains(&a.code));
        let toggle = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
            render_toggle(
                all_selected,
                select_all_str,
                deselect_all_str,
                impersonating,
                sink,
            );
        });
        let grid_items = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
            for (index, ability) in catalog.iter().enumerate() {
                render_ability(index, ability, selected, impersonating, sink);
            }
        });
        sink.render(kxed_view::view! {
            <fieldset class="kxed-fly-pat-abilities">
                <legend>{legend_text.as_str()}</legend>
                <div class="kxed-fly-pat-abilities-head">
                    <p class="kxed-account-note">{optional_hint.as_str()}</p>
                    {toggle}
                </div>
                <div class="kxed-fly-pat-ability-grid">{grid_items}</div>
            </fieldset>
        });
    }
}

fn render_ability(
    index: usize,
    ability: &AbilityOption,
    selected: &BTreeSet<String>,
    impersonating: bool,
    sink: &mut RenderSink<'_>,
) {
    let id = format!("kxed-fly-pat-ability-{index}");
    let is_checked = selected.contains(&ability.code);
    sink.render(kxed_view::view! {
        <label class="kxed-fly-pat-ability" for={id.as_str()}>
            <input
                class="kxed-checkbox"
                type="checkbox"
                id={id.as_str()}
                name="abilities"
                value={ability.code.as_str()}
                checked={is_checked}
                disabled={impersonating}
            >
            <div class="kxed-fly-pat-ability-body">
                <div class="kxed-fly-pat-ability-head">
                    <span class="kxed-fly-pat-ability-label">{ability.label.as_str()}</span>
                    <code class="kxed-fly-pat-ability-code">{ability.code.as_str()}</code>
                </div>
                @if !ability.description.is_empty() {
                    <p class="kxed-fly-pat-ability-desc">{ability.description.as_str()}</p>
                }
            </div>
        </label>
    });
}

fn render_toggle(
    all_selected: bool,
    select_all_label: &str,
    deselect_all_label: &str,
    impersonating: bool,
    sink: &mut RenderSink<'_>,
) {
    let label = if all_selected {
        deselect_all_label
    } else {
        select_all_label
    };
    sink.render(kxed_view::view! {
        <button
            type="button"
            class="kxed-button kxed-button-ghost kxed-button-xs kxed-fly-pat-group-toggle"
            data-kxed-pat-group-toggle="true"
            data-label-select-all={select_all_label}
            data-label-deselect-all={deselect_all_label}
            aria-pressed={if all_selected { "true" } else { "false" }}
            disabled={impersonating}
        >
            {label}
        </button>
    });
}
