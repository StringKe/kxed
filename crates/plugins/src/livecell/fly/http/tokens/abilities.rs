use crate::livecell::fly::http::words::Words;
use kxed_livecell::fly::account::AbilityOption;
use kxed_livecell::View;
use std::collections::BTreeSet;

pub(super) fn render_abilities_block<'a>(
    words: &Words,
    catalog: &'a [AbilityOption],
    impersonating: bool,
    selected: &'a BTreeSet<String>,
) -> impl View + 'a {
    let select_all = words.t("fly-api-tokens-select-all");
    let deselect_all = words.t("fly-api-tokens-deselect-all");
    let other_group = words.t("fly-api-tokens-other-group");
    let legend = words.t("fly-api-tokens-abilities");
    let hint = words.t("fly-api-tokens-abilities-optional-hint");
    type AbilityGroup<'a> = (Option<&'a str>, Vec<(usize, &'a AbilityOption)>);
    let mut groups: Vec<AbilityGroup<'_>> = Vec::new();
    if catalog.iter().any(|ability| ability.group.is_some()) {
        for (index, ability) in catalog.iter().enumerate() {
            let key = ability.group.as_deref();
            if let Some((_, items)) = groups.iter_mut().find(|(name, _)| *name == key) {
                items.push((index, ability));
            } else {
                groups.push((key, vec![(index, ability)]));
            }
        }
    }

    kxed_view::view! {
        <fieldset class="kxed-fly-pat-abilities">
            <legend>{legend.as_str()}</legend>
            @if groups.is_empty() {
                <div class="kxed-fly-pat-abilities-head">
                    <p class="kxed-account-note">{hint.as_str()}</p>
                    @let all_selected = catalog.iter().all(|a| selected.contains(&a.code));
                    {render_toggle(all_selected, &select_all, &deselect_all, impersonating)}
                </div>
                <div class="kxed-fly-pat-ability-grid">
                    @for (index, ability) in catalog.iter().enumerate() key=index {
                        {render_ability(index, ability, selected, impersonating)}
                    }
                </div>
            } else {
                <p class="kxed-account-note">{hint.as_str()}</p>
                <div class="kxed-fly-pat-ability-groups">
                    @for (group_name, items) in &groups {
                        <div class="kxed-fly-pat-ability-group">
                            <div class="kxed-fly-pat-ability-group-header">
                                <span class="kxed-fly-pat-ability-group-title">
                                    {group_name.unwrap_or(other_group.as_str())}
                                </span>
                                @let all_selected = items.iter().all(|(_, a)| selected.contains(&a.code));
                                {render_toggle(all_selected, &select_all, &deselect_all, impersonating)}
                            </div>
                            <div class="kxed-fly-pat-ability-grid">
                                @for (index, ability) in items key=*index {
                                    {render_ability(*index, ability, selected, impersonating)}
                                }
                            </div>
                        </div>
                    }
                </div>
            }
        </fieldset>
    }
}

fn render_ability<'a>(
    index: usize,
    ability: &'a AbilityOption,
    selected: &BTreeSet<String>,
    impersonating: bool,
) -> impl View + 'a {
    let id = format!("kxed-fly-pat-ability-{index}");
    let is_checked = selected.contains(&ability.code);
    kxed_view::view! {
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
    }
}

fn render_toggle<'a>(
    all_selected: bool,
    select_all_label: &'a str,
    deselect_all_label: &'a str,
    impersonating: bool,
) -> impl View + 'a {
    let label = if all_selected {
        deselect_all_label
    } else {
        select_all_label
    };
    kxed_view::view! {
        <button
            type="button"
            class="kxed-button kxed-button-subtle kxed-color-gray kxed-button-xs kxed-fly-pat-group-toggle"
            data-kxed-pat-group-toggle="true"
            data-label-select-all={select_all_label}
            data-label-deselect-all={deselect_all_label}
            aria-pressed={if all_selected { "true" } else { "false" }}
            disabled={impersonating}
        >
            {label}
        </button>
    }
}
