use crate::livecell::fly::http::words::Words;
use kxed_livecell::elements::{
    HtmlButton, HtmlCode, HtmlDiv, HtmlFieldset, HtmlInput, HtmlLabel, HtmlLegend, HtmlP, HtmlSpan,
    ToHtml,
};
use kxed_livecell::fly::account::AbilityOption;
use kxed_livecell::Html as Content;
use std::collections::BTreeSet;

pub(super) fn abilities_block(
    words: &Words,
    catalog: &[AbilityOption],
    impersonating: bool,
    selected: &BTreeSet<String>,
) -> Content {
    let t = |key: &str| words.t(key);
    if catalog.is_empty() {
        return HtmlP::new()
            .class("kxed-account-note")
            .child(Content::text(&t("fly-api-tokens-abilities-full-hint")))
            .to_html();
    }
    let select_all_label = t("fly-api-tokens-select-all");
    let deselect_all_label = t("fly-api-tokens-deselect-all");
    let other_group_label = t("fly-api-tokens-other-group");
    let has_groups = catalog.iter().any(|a| a.group.is_some());
    let render_ability = |(index, ability): (usize, &AbilityOption)| {
        let id = format!("kxed-fly-pat-ability-{index}");
        let mut input = HtmlInput::new()
            .class("kxed-checkbox")
            .r#type("checkbox")
            .attr("id", &id)
            .attr("name", "abilities")
            .attr("value", &ability.code);
        if selected.contains(&ability.code) {
            input = input.attr("checked", "");
        }
        if impersonating {
            input = input.attr("disabled", "");
        }
        let head = HtmlDiv::new()
            .class("kxed-fly-pat-ability-head")
            .child(
                HtmlSpan::new()
                    .class("kxed-fly-pat-ability-label")
                    .child(Content::text(&ability.label)),
            )
            .child(
                HtmlCode::new()
                    .class("kxed-fly-pat-ability-code")
                    .child(Content::text(&ability.code)),
            );
        let mut body = HtmlDiv::new()
            .class("kxed-fly-pat-ability-body")
            .child(head);
        if !ability.description.is_empty() {
            body = body.child(
                HtmlP::new()
                    .class("kxed-fly-pat-ability-desc")
                    .child(Content::text(&ability.description)),
            );
        }
        HtmlLabel::new()
            .class("kxed-fly-pat-ability")
            .attr("for", &id)
            .child(input)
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
            .child(Content::text(if all_selected {
                &deselect_all_label
            } else {
                &select_all_label
            }));
        if impersonating {
            btn = btn.attr("disabled", "");
        }
        btn.to_html()
    };

    let mut fieldset = HtmlFieldset::new()
        .class("kxed-fly-pat-abilities")
        .child(HtmlLegend::new().child(Content::text(&t("fly-api-tokens-abilities"))));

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
        let rendered_groups = groups.into_iter().map(|(group_name, items)| {
            let title = group_name.unwrap_or(&other_group_label);
            let all_selected =
                !items.is_empty() && items.iter().all(|(_, a)| selected.contains(&a.code));
            let header = HtmlDiv::new()
                .class("kxed-fly-pat-ability-group-header")
                .child(
                    HtmlSpan::new()
                        .class("kxed-fly-pat-ability-group-title")
                        .child(Content::text(title)),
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
                    .child(Content::text(&t("fly-api-tokens-abilities-optional-hint"))),
            )
            .child(
                HtmlDiv::new()
                    .class("kxed-fly-pat-ability-groups")
                    .children(rendered_groups),
            );
    } else {
        let all_selected =
            !catalog.is_empty() && catalog.iter().all(|a| selected.contains(&a.code));
        fieldset = fieldset
            .child(
                HtmlDiv::new()
                    .class("kxed-fly-pat-abilities-head")
                    .child(
                        HtmlP::new()
                            .class("kxed-account-note")
                            .child(Content::text(&t("fly-api-tokens-abilities-optional-hint"))),
                    )
                    .child(make_toggle(all_selected)),
            )
            .child(
                HtmlDiv::new()
                    .class("kxed-fly-pat-ability-grid")
                    .children(catalog.iter().enumerate().map(&render_ability)),
            );
    }
    fieldset.to_html()
}
