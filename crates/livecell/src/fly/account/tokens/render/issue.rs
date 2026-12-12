use super::super::page::{ApiTokensPage, ACTION_ISSUE};
use super::super::{expiry_choices, AbilityOption, MAX_API_TOKEN_NAME_CHARS};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::{MessageArg, RenderCtx, RenderSink};

pub(super) fn issue_card(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    let max_days = page.service.max_expiry_days();
    let choices = expiry_choices(max_days);

    sink.buf
        .push_static("<section class=\"kxed-fly-pat-card\"><h2>");
    sink.buf.push_escaped(&t("fly-api-tokens-create-heading"));
    sink.buf
        .push_static("</h2><form class=\"kxed-fly-pat-form\" data-livecell-submit=\"");
    sink.buf.push_attr_escaped(ACTION_ISSUE);
    sink.buf
        .push_static("\"><div class=\"kxed-fly-pat-inline-fields\">");

    sink.buf
        .push_static("<div class=\"kxed-field\"><label class=\"kxed-label\" for=\"kxed-fly-pat-name\">");
    sink.buf.push_escaped(&t("fly-api-tokens-name"));
    sink.buf
        .push_static("</label><div class=\"kxed-input-wrap\"><input class=\"kxed-input\" type=\"text\" id=\"kxed-fly-pat-name\" name=\"name\" value=\"");
    sink.buf.push_attr_escaped(&page.name);
    sink.buf.push_static("\" placeholder=\"");
    sink.buf
        .push_attr_escaped(&t("fly-api-tokens-name-placeholder"));
    sink.buf.push_static("\" maxlength=\"");
    sink.buf.push_usize(MAX_API_TOKEN_NAME_CHARS);
    sink.buf
        .push_static("\" autocomplete=\"off\" data-1p-ignore=\"true\" data-livecell-model=\"field:name\"");
    if page.impersonating {
        sink.buf.push_static(" disabled");
    }
    sink.buf.push_static("></div></div>");

    let expires_label = t("fly-api-tokens-expires-in");
    let expiry_options = choices.into_iter().map(|days| {
        let label = crate::fly::i18n::text(
            ctx,
            "fly-api-tokens-expiry-days",
            &[("days", MessageArg::from(i64::from(days)))],
        );
        SimpleOption::new(days.to_string(), label)
    });
    sink.buf
        .push_static("<div class=\"kxed-field\"><label class=\"kxed-label\" for=\"kxed-fly-pat-expiry\">");
    sink.buf.push_escaped(&expires_label);
    sink.buf.push_static("</label>");
    SimpleSelect::new(&expires_label, page.expires_in_days.to_string())
        .id("kxed-fly-pat-expiry")
        .name("expires_in_days")
        .model("field:expires_in_days")
        .disabled_if(page.impersonating)
        .options(expiry_options)
        .render(sink);
    sink.buf.push_static("</div></div>");

    render_abilities_block(page, ctx, sink);

    sink.buf
        .push_static("<button type=\"submit\" class=\"kxed-button kxed-color-primary\"");
    if page.impersonating {
        sink.buf.push_static(" disabled");
    }
    sink.buf.push_static(">");
    sink.buf.push_escaped(&t("fly-api-tokens-create"));
    sink.buf.push_static("</button></form></section>");
}

fn render_abilities_block(page: &ApiTokensPage, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    let t = |key: &str| crate::fly::i18n::text(ctx, key, &[]);
    if page.abilities.is_empty() {
        sink.buf.push_static("<p class=\"kxed-account-note\">");
        sink.buf
            .push_escaped(&t("fly-api-tokens-abilities-full-hint"));
        sink.buf.push_static("</p>");
        return;
    }
    let select_all_label = t("fly-api-tokens-select-all");
    let deselect_all_label = t("fly-api-tokens-deselect-all");
    let other_group_label = t("fly-api-tokens-other-group");
    let has_groups = page.abilities.iter().any(|a| a.group.is_some());
    let render_ability = |index: usize, ability: &AbilityOption, sink: &mut RenderSink<'_>| {
        let input_id = format!("kxed-fly-pat-ability-{index}");
        sink.buf
            .push_static("<label class=\"kxed-fly-pat-ability\" for=\"");
        sink.buf.push_attr_escaped(&input_id);
        sink.buf
            .push_static("\"><input class=\"kxed-checkbox\" type=\"checkbox\" id=\"");
        sink.buf.push_attr_escaped(&input_id);
        sink.buf.push_static("\" name=\"abilities\" value=\"");
        sink.buf.push_attr_escaped(&ability.code);
        sink.buf.push_static(
            "\" data-livecell-model=\"field:abilities\" data-livecell-value=\"array\" data-livecell-events=\"change\"",
        );
        if page.selected_abilities.contains(&ability.code) {
            sink.buf.push_static(" checked");
        }
        if page.impersonating {
            sink.buf.push_static(" disabled");
        }
        sink.buf
            .push_static("><div class=\"kxed-fly-pat-ability-body\"><div class=\"kxed-fly-pat-ability-head\"><span class=\"kxed-fly-pat-ability-label\">");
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
        if page.impersonating {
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
        for (index, ability) in page.abilities.iter().enumerate() {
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
            let all_selected = !items.is_empty()
                && items
                    .iter()
                    .all(|(_, a)| page.selected_abilities.contains(&a.code));
            sink.buf
                .push_static("<div class=\"kxed-fly-pat-ability-group\"><div class=\"kxed-fly-pat-ability-group-header\"><span class=\"kxed-fly-pat-ability-group-title\">");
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
        let all_selected = !page.abilities.is_empty()
            && page
                .abilities
                .iter()
                .all(|a| page.selected_abilities.contains(&a.code));
        sink.buf
            .push_static("<div class=\"kxed-fly-pat-abilities-head\"><p class=\"kxed-account-note\">");
        sink.buf
            .push_escaped(&t("fly-api-tokens-abilities-optional-hint"));
        sink.buf.push_static("</p>");
        render_toggle(all_selected, sink);
        sink.buf
            .push_static("</div><div class=\"kxed-fly-pat-ability-grid\">");
        for (index, ability) in page.abilities.iter().enumerate() {
            render_ability(index, ability, sink);
        }
        sink.buf.push_static("</div>");
    }
    sink.buf.push_static("</fieldset>");
}
