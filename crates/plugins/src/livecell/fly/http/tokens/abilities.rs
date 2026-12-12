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
        sink.buf.push_static("<p class=\"kxed-account-note\">");
        sink.buf
            .push_escaped(&t("fly-api-tokens-abilities-full-hint"));
        sink.buf.push_static("</p>");
        return;
    }
    let select_all_label = t("fly-api-tokens-select-all");
    let deselect_all_label = t("fly-api-tokens-deselect-all");
    let other_group_label = t("fly-api-tokens-other-group");
    let has_groups = catalog.iter().any(|a| a.group.is_some());
    let render_ability = |index: usize, ability: &AbilityOption, sink: &mut RenderSink<'_>| {
        let id = format!("kxed-fly-pat-ability-{index}");
        sink.buf
            .push_static("<label class=\"kxed-fly-pat-ability\" for=\"");
        sink.buf.push_attr_escaped(&id);
        sink.buf
            .push_static("\"><input class=\"kxed-checkbox\" type=\"checkbox\" id=\"");
        sink.buf.push_attr_escaped(&id);
        sink.buf.push_static("\" name=\"abilities\" value=\"");
        sink.buf.push_attr_escaped(&ability.code);
        sink.buf.push_static("\"");
        if selected.contains(&ability.code) {
            sink.buf.push_static(" checked");
        }
        if impersonating {
            sink.buf.push_static(" disabled");
        }
        sink.buf.push_static(
            "><div class=\"kxed-fly-pat-ability-body\"><div class=\"kxed-fly-pat-ability-head\"><span class=\"kxed-fly-pat-ability-label\">",
        );
        sink.buf.push_escaped(&ability.label);
        sink.buf
            .push_static("</span><code class=\"kxed-fly-pat-ability-code\">");
        sink.buf.push_escaped(&ability.code);
        sink.buf.push_static("</code></div>");
        if !ability.description.is_empty() {
            sink.buf
                .push_static("<p class=\"kxed-fly-pat-ability-desc\">");
            sink.buf.push_escaped(&ability.description);
            sink.buf.push_static("</p>");
        }
        sink.buf.push_static("</div></label>");
    };
    let render_toggle = |all_selected: bool, sink: &mut RenderSink<'_>| {
        sink.buf.push_static(
            "<button type=\"button\" class=\"kxed-button kxed-button-ghost kxed-button-xs kxed-fly-pat-group-toggle\" data-kxed-pat-group-toggle=\"true\" data-label-select-all=\"",
        );
        sink.buf.push_attr_escaped(&select_all_label);
        sink.buf.push_static("\" data-label-deselect-all=\"");
        sink.buf.push_attr_escaped(&deselect_all_label);
        sink.buf.push_static("\" aria-pressed=\"");
        sink.buf
            .push_static(if all_selected { "true" } else { "false" });
        sink.buf.push_static("\"");
        if impersonating {
            sink.buf.push_static(" disabled");
        }
        sink.buf.push_static(">");
        sink.buf.push_escaped(if all_selected {
            &deselect_all_label
        } else {
            &select_all_label
        });
        sink.buf.push_static("</button>");
    };

    sink.buf
        .push_static("<fieldset class=\"kxed-fly-pat-abilities\"><legend>");
    sink.buf.push_escaped(&t("fly-api-tokens-abilities"));
    sink.buf.push_static("</legend>");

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
        sink.buf.push_static("<p class=\"kxed-account-note\">");
        sink.buf
            .push_escaped(&t("fly-api-tokens-abilities-optional-hint"));
        sink.buf
            .push_static("</p><div class=\"kxed-fly-pat-ability-groups\">");
        for (group_name, items) in groups {
            let title = group_name.unwrap_or(&other_group_label);
            let all_selected =
                !items.is_empty() && items.iter().all(|(_, a)| selected.contains(&a.code));
            sink.buf.push_static(
                "<div class=\"kxed-fly-pat-ability-group\"><div class=\"kxed-fly-pat-ability-group-header\"><span class=\"kxed-fly-pat-ability-group-title\">",
            );
            sink.buf.push_escaped(title);
            sink.buf.push_static("</span>");
            render_toggle(all_selected, sink);
            sink.buf
                .push_static("</div><div class=\"kxed-fly-pat-ability-grid\">");
            for (index, ability) in items {
                render_ability(index, ability, sink);
            }
            sink.buf.push_static("</div></div>");
        }
        sink.buf.push_static("</div>");
    } else {
        let all_selected =
            !catalog.is_empty() && catalog.iter().all(|a| selected.contains(&a.code));
        sink.buf
            .push_static("<div class=\"kxed-fly-pat-abilities-head\"><p class=\"kxed-account-note\">");
        sink.buf
            .push_escaped(&t("fly-api-tokens-abilities-optional-hint"));
        sink.buf.push_static("</p>");
        render_toggle(all_selected, sink);
        sink.buf
            .push_static("</div><div class=\"kxed-fly-pat-ability-grid\">");
        for (index, ability) in catalog.iter().enumerate() {
            render_ability(index, ability, sink);
        }
        sink.buf.push_static("</div>");
    }
    sink.buf.push_static("</fieldset>");
}
