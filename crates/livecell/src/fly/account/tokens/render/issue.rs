use super::super::page::{ApiTokensPage, ACTION_ISSUE};
use super::super::{expiry_choices, AbilityOption, MAX_API_TOKEN_NAME_CHARS};
use crate::sdui::elements::{
    HtmlButton, HtmlCode, HtmlDiv, HtmlFieldset, HtmlForm, HtmlH2, HtmlInput, HtmlLabel,
    HtmlLegend, HtmlP, HtmlSection, HtmlSpan, ToHtml,
};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::{Html, MessageArg, RenderCtx};

pub(super) fn issue_card(page: &ApiTokensPage, ctx: &RenderCtx<'_>) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let max_days = page.service.max_expiry_days();
    let choices = expiry_choices(max_days);
    let mut name_input = HtmlInput::new()
        .class("kxed-input")
        .r#type("text")
        .attr("id", "kxed-fly-pat-name")
        .attr("name", "name")
        .attr("value", &page.name)
        .attr("placeholder", t("fly-api-tokens-name-placeholder"))
        .attr("maxlength", MAX_API_TOKEN_NAME_CHARS.to_string())
        .attr("autocomplete", "off")
        .attr("data-1p-ignore", "true")
        .data("livecell-model", "field:name");
    if page.impersonating {
        name_input = name_input.attr("disabled", "");
    }
    let name_field = HtmlDiv::new()
        .class("kxed-field")
        .child(
            HtmlLabel::new()
                .class("kxed-label")
                .attr("for", "kxed-fly-pat-name")
                .child(Html::text(&t("fly-api-tokens-name"))),
        )
        .child(HtmlDiv::new().class("kxed-input-wrap").child(name_input));

    let abilities_block = render_abilities_block(page, ctx);

    let expires_label = t("fly-api-tokens-expires-in");
    let expiry_options = choices.into_iter().map(|days| {
        let label = crate::fly::i18n::text(
            ctx,
            "fly-api-tokens-expiry-days",
            &[("days", MessageArg::from(i64::from(days)))],
        );
        SimpleOption::new(days.to_string(), label)
    });
    let select = SimpleSelect::new(&expires_label, page.expires_in_days.to_string())
        .id("kxed-fly-pat-expiry")
        .name("expires_in_days")
        .model("field:expires_in_days")
        .disabled_if(page.impersonating)
        .options(expiry_options)
        .render();
    let expiry_field = HtmlDiv::new()
        .class("kxed-field")
        .child(
            HtmlLabel::new()
                .class("kxed-label")
                .attr("for", "kxed-fly-pat-expiry")
                .child(Html::text(&expires_label)),
        )
        .child(select);

    let mut submit = HtmlButton::new()
        .r#type("submit")
        .class("kxed-button kxed-color-primary")
        .child(Html::text(&t("fly-api-tokens-create")));
    if page.impersonating {
        submit = submit.attr("disabled", "");
    }

    let inline_fields = HtmlDiv::new()
        .class("kxed-fly-pat-inline-fields")
        .child(name_field)
        .child(expiry_field);

    let form = HtmlForm::new()
        .class("kxed-fly-pat-form")
        .data("livecell-submit", ACTION_ISSUE)
        .child(inline_fields)
        .child(abilities_block)
        .child(submit);

    HtmlSection::new()
        .class("kxed-fly-pat-card")
        .child(HtmlH2::new().child(Html::text(&t("fly-api-tokens-create-heading"))))
        .child(form)
        .to_html()
}

fn render_abilities_block(page: &ApiTokensPage, ctx: &RenderCtx<'_>) -> Html {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    if page.abilities.is_empty() {
        return HtmlP::new()
            .class("kxed-account-note")
            .child(Html::text(&t("fly-api-tokens-abilities-full-hint")))
            .to_html();
    }
    let select_all_label = t("fly-api-tokens-select-all");
    let deselect_all_label = t("fly-api-tokens-deselect-all");
    let other_group_label = t("fly-api-tokens-other-group");
    let has_groups = page.abilities.iter().any(|a| a.group.is_some());
    let render_ability = |(index, ability): (usize, &AbilityOption)| {
        let input_id = format!("kxed-fly-pat-ability-{index}");
        let mut checkbox = HtmlInput::new()
            .class("kxed-checkbox")
            .r#type("checkbox")
            .attr("id", &input_id)
            .attr("name", "abilities")
            .attr("value", &ability.code)
            .data("livecell-model", "field:abilities")
            .data("livecell-value", "array")
            .data("livecell-events", "change");
        if page.selected_abilities.contains(&ability.code) {
            checkbox = checkbox.attr("checked", "");
        }
        if page.impersonating {
            checkbox = checkbox.attr("disabled", "");
        }
        let head = HtmlDiv::new()
            .class("kxed-fly-pat-ability-head")
            .child(
                HtmlSpan::new()
                    .class("kxed-fly-pat-ability-label")
                    .child(Html::text(&ability.label)),
            )
            .child(
                HtmlCode::new()
                    .class("kxed-fly-pat-ability-code")
                    .child(Html::text(&ability.code)),
            );
        let mut body = HtmlDiv::new()
            .class("kxed-fly-pat-ability-body")
            .child(head);
        if !ability.description.is_empty() {
            body = body.child(
                HtmlP::new()
                    .class("kxed-fly-pat-ability-desc")
                    .child(Html::text(&ability.description)),
            );
        }
        HtmlLabel::new()
            .class("kxed-fly-pat-ability")
            .attr("for", &input_id)
            .child(checkbox)
            .child(body)
            .to_html()
    };
    let make_toggle = |all_selected: bool| {
        let mut btn = HtmlButton::new()
            .r#type("button")
            .class("kxed-button kxed-button-ghost kxed-button-xs kxed-fly-pat-group-toggle")
            .data("kxed-pat-group-toggle", "true")
            .data("label-select-all", &select_all_label)
            .data("label-deselect-all", &deselect_all_label)
            .aria("pressed", if all_selected { "true" } else { "false" })
            .child(Html::text(if all_selected {
                &deselect_all_label
            } else {
                &select_all_label
            }));
        if page.impersonating {
            btn = btn.attr("disabled", "");
        }
        btn.to_html()
    };

    let mut fieldset = HtmlFieldset::new()
        .class("kxed-fly-pat-abilities")
        .child(HtmlLegend::new().child(Html::text(&t("fly-api-tokens-abilities"))));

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
        let rendered_groups = groups.into_iter().map(|(group_name, items)| {
            let title = group_name.unwrap_or(&other_group_label);
            let all_selected = !items.is_empty()
                && items
                    .iter()
                    .all(|(_, a)| page.selected_abilities.contains(&a.code));
            let header = HtmlDiv::new()
                .class("kxed-fly-pat-ability-group-header")
                .child(
                    HtmlSpan::new()
                        .class("kxed-fly-pat-ability-group-title")
                        .child(Html::text(title)),
                )
                .child(make_toggle(all_selected));
            let grid = HtmlDiv::new()
                .class("kxed-fly-pat-ability-grid")
                .children(items.into_iter().map(&render_ability));
            HtmlDiv::new()
                .class("kxed-fly-pat-ability-group")
                .child(header)
                .child(grid)
                .to_html()
        });
        fieldset = fieldset
            .child(
                HtmlP::new()
                    .class("kxed-account-note")
                    .child(Html::text(&t("fly-api-tokens-abilities-optional-hint"))),
            )
            .child(
                HtmlDiv::new()
                    .class("kxed-fly-pat-ability-groups")
                    .children(rendered_groups),
            );
    } else {
        let all_selected = !page.abilities.is_empty()
            && page
                .abilities
                .iter()
                .all(|a| page.selected_abilities.contains(&a.code));
        fieldset = fieldset
            .child(
                HtmlDiv::new()
                    .class("kxed-fly-pat-abilities-head")
                    .child(
                        HtmlP::new()
                            .class("kxed-account-note")
                            .child(Html::text(&t("fly-api-tokens-abilities-optional-hint"))),
                    )
                    .child(make_toggle(all_selected)),
            )
            .child(
                HtmlDiv::new()
                    .class("kxed-fly-pat-ability-grid")
                    .children(page.abilities.iter().enumerate().map(&render_ability)),
            );
    }
    fieldset.to_html()
}
