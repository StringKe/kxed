use super::super::page::{ApiTokensPage, ACTION_ISSUE};
use super::super::{expiry_choices, AbilityOption, MAX_API_TOKEN_NAME_CHARS};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::{MessageArg, RenderCtx, RenderSink};
use kxed_view::{view, Lazy, View};

pub(super) fn issue_card<'a>(page: &'a ApiTokensPage, ctx: &'a RenderCtx<'a>) -> impl View + 'a {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let max_days = page.service.max_expiry_days();
    let choices = expiry_choices(max_days);
    let expires_label = t("fly-api-tokens-expires-in");
    let heading = t("fly-api-tokens-create-heading");
    let name_label = t("fly-api-tokens-name");
    let name_placeholder = t("fly-api-tokens-name-placeholder");
    let max_len = MAX_API_TOKEN_NAME_CHARS.to_string();
    let submit_label = t("fly-api-tokens-create");

    view! {
        <section class="kxed-fly-pat-card">
            <h2>{&heading}</h2>
            <form class="kxed-fly-pat-form" data-livecell-submit=ACTION_ISSUE>
                <div class="kxed-fly-pat-inline-fields">
                    <div class="kxed-field">
                        <label class="kxed-label" for="kxed-fly-pat-name">
                            <span class="kxed-required" aria-hidden="true">"* "</span>
                            {&name_label}
                        </label>
                        <div class="kxed-input-wrap">
                            <input
                                class="kxed-input"
                                type="text"
                                id="kxed-fly-pat-name"
                                name="name"
                                required
                                value=&page.name
                                placeholder=&name_placeholder
                                maxlength=&max_len
                                autocomplete="off"
                                data-1p-ignore="true"
                                data-livecell-model="field:name"
                                disabled={page.impersonating}
                            >
                        </div>
                    </div>
                    <div class="kxed-field">
                        <label class="kxed-label" for="kxed-fly-pat-expiry">{&expires_label}</label>
                        {Lazy::new(|s: &mut RenderSink<'_>| {
                            let expiry_options = choices.iter().map(|&days| {
                                let label = crate::fly::i18n::text(
                                    ctx,
                                    "fly-api-tokens-expiry-days",
                                    &[("days", MessageArg::from(i64::from(days)))],
                                );
                                SimpleOption::new(days.to_string(), label)
                            });
                            SimpleSelect::new(&expires_label, page.expires_in_days.to_string())
                                .id("kxed-fly-pat-expiry")
                                .name("expires_in_days")
                                .model("field:expires_in_days")
                                .disabled_if(page.impersonating)
                                .options(expiry_options)
                                .render(s);
                        })}
                    </div>
                </div>
                {Lazy::new(|s: &mut RenderSink<'_>| render_abilities_block(page, ctx, s))}
                <button
                    type="submit"
                    class="kxed-button kxed-color-primary"
                    disabled={page.impersonating}
                >
                    {&submit_label}
                </button>
            </form>
        </section>
    }
}

fn render_abilities_block(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    if page.abilities.is_empty() {
        let full_hint = t("fly-api-tokens-abilities-full-hint");
        sink.render(view! {
            <p class="kxed-account-note">{&full_hint}</p>
        });
        return;
    }
    crate::sdui::bundles::push_ui_extras(sink);
    let select_all_label = t("fly-api-tokens-select-all");
    let deselect_all_label = t("fly-api-tokens-deselect-all");
    let other_group_label = t("fly-api-tokens-other-group");
    let abilities_legend = t("fly-api-tokens-abilities");
    let optional_hint = t("fly-api-tokens-abilities-optional-hint");
    let select_all_label = select_all_label.as_str();
    let deselect_all_label = deselect_all_label.as_str();
    let other_group_label = other_group_label.as_str();
    let abilities_legend = abilities_legend.as_str();
    let optional_hint = optional_hint.as_str();
    let has_groups = page.abilities.iter().any(|a| a.group.is_some());

    let render_ability = |index: usize, ability: &AbilityOption, s: &mut RenderSink<'_>| {
        let input_id = format!("kxed-fly-pat-ability-{index}");
        let input_id = input_id.as_str();
        let is_checked = page.selected_abilities.contains(&ability.code);
        s.render(view! {
            <label class="kxed-fly-pat-ability" for=input_id>
                <input
                    class="kxed-checkbox"
                    type="checkbox"
                    id=input_id
                    name="abilities"
                    value=&ability.code
                    data-livecell-model="field:abilities"
                    data-livecell-value="array"
                    data-livecell-events="change"
                    checked={is_checked}
                    disabled={page.impersonating}
                >
                <div class="kxed-fly-pat-ability-body">
                    <div class="kxed-fly-pat-ability-head">
                        <span class="kxed-fly-pat-ability-label">{&ability.label}</span>
                        <code class="kxed-fly-pat-ability-code">{&ability.code}</code>
                    </div>
                    @if !ability.description.is_empty() {
                        <p class="kxed-fly-pat-ability-desc">{&ability.description}</p>
                    }
                </div>
            </label>
        });
    };
    let render_toggle = |all_selected: bool, s: &mut RenderSink<'_>| {
        let pressed = if all_selected { "true" } else { "false" };
        let label = if all_selected {
            deselect_all_label
        } else {
            select_all_label
        };
        s.render(view! {
            <button
                type="button"
                class="kxed-button kxed-button-subtle kxed-color-gray kxed-fly-pat-group-toggle"
                data-kxed-size="compact-xs"
                data-kxed-pat-group-toggle="true"
                data-label-select-all=select_all_label
                data-label-deselect-all=deselect_all_label
                aria-pressed=pressed
                disabled={page.impersonating}
            >
                {label}
            </button>
        });
    };
    let render_ability = &render_ability;
    let render_toggle = &render_toggle;

    if has_groups {
        type AbilityGroup<'a> = (Option<&'a str>, Vec<(usize, &'a AbilityOption)>);
        let mut groups: Vec<AbilityGroup<'_>> = Vec::new();
        for (index, ability) in page.abilities.iter().enumerate() {
            let key = ability.group.as_deref();
            if let Some((_, items)) = groups.iter_mut().find(|(k, _)| *k == key) {
                items.push((index, ability));
            } else {
                groups.push((key, vec![(index, ability)]));
            }
        }
        let groups = groups.as_slice();
        sink.render(view! {
            <fieldset class="kxed-fly-pat-abilities">
                <legend>{abilities_legend}</legend>
                <p class="kxed-account-note">{optional_hint}</p>
                <div class="kxed-fly-pat-ability-groups">
                    @for (group_name, items) in groups key=group_name.unwrap_or("") {
                        <div class="kxed-fly-pat-ability-group">
                            <div class="kxed-fly-pat-ability-group-header">
                                <span class="kxed-fly-pat-ability-group-title">
                                    {group_name.unwrap_or(other_group_label)}
                                </span>
                                {Lazy::new(|s: &mut RenderSink<'_>| {
                                    let all_selected = !items.is_empty()
                                        && items
                                            .iter()
                                            .all(|(_, a)| page.selected_abilities.contains(&a.code));
                                    render_toggle(all_selected, s);
                                })}
                            </div>
                            <div class="kxed-fly-pat-ability-grid">
                                {Lazy::new(|s: &mut RenderSink<'_>| {
                                    for &(index, ability) in items {
                                        render_ability(index, ability, s);
                                    }
                                })}
                            </div>
                        </div>
                    }
                </div>
            </fieldset>
        });
    } else {
        let all_selected = !page.abilities.is_empty()
            && page
                .abilities
                .iter()
                .all(|a| page.selected_abilities.contains(&a.code));
        sink.render(view! {
            <fieldset class="kxed-fly-pat-abilities">
                <legend>{abilities_legend}</legend>
                <div class="kxed-fly-pat-abilities-head">
                    <p class="kxed-account-note">{optional_hint}</p>
                    {Lazy::new(|s: &mut RenderSink<'_>| render_toggle(all_selected, s))}
                </div>
                <div class="kxed-fly-pat-ability-grid">
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        for (index, ability) in page.abilities.iter().enumerate() {
                            render_ability(index, ability, s);
                        }
                    })}
                </div>
            </fieldset>
        });
    }
}
