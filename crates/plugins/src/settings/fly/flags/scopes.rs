//! 范围覆写展开区与紧凑行内表单渲染（不生成 `.kxed-resource-form`，保持表格页全宽布局）。

use super::render::text;
use super::{SCOPE_RESET, SCOPE_SAVE};
use crate::settings::{FeatureSummary, ScopeOption};
use kxed_livecell::elements::{HtmlCode, HtmlDiv, HtmlP, HtmlSpan, HtmlTd, HtmlTr, ToHtml};
use kxed_livecell::fly::sdui::{
    Alert, Badge, Button, Color, Html, PageLanguage, RenderCtx, Schema, SchemaRender, Select,
    SelectOption, Size, TextInput, Toggle,
};
use serde_json::json;

#[derive(Clone, Copy)]
pub(super) enum ScopeInput<'a> {
    Select(&'a [ScopeOption]),
    CustomInput,
}

pub(super) fn scope_form_schema(page: &impl PageLanguage, input: ScopeInput<'_>) -> Schema {
    let schema = match input {
        ScopeInput::Select(options) => Schema::new().component(
            Select::make("scope")
                .label(text(page, "features-field-scope"))
                .placeholder(text(page, "features-field-scope-select-placeholder"))
                .helper_text(text(page, "features-field-scope-select-help"))
                .options(
                    options
                        .iter()
                        .map(|opt| SelectOption::new(opt.value.clone(), opt.label.clone())),
                )
                .searchable()
                .required(),
        ),
        ScopeInput::CustomInput => Schema::new().component(
            TextInput::make("scope")
                .label(text(page, "features-field-scope"))
                .helper_text(text(page, "features-field-scope-help"))
                .required(),
        ),
    };
    schema.component(
        Toggle::make("active")
            .label(text(page, "features-field-active"))
            .helper_text(text(page, "features-field-active-help")),
    )
}

pub(super) fn render_expanded_row(
    ctx: &RenderCtx<'_>,
    item: &FeatureSummary,
    input: ScopeInput<'_>,
    load_error: bool,
) -> Html {
    let mut panel = HtmlDiv::new().class("kxed-features-scope-panel");
    if load_error {
        panel = panel.child(ctx.render(Alert::warning(text(
            ctx,
            "features-scope-options-load-failed",
        ))));
    }
    if !item.scopes.is_empty() {
        let mut list = HtmlDiv::new().class("kxed-features-scope-list");
        for entry in &item.scopes {
            let badge = if entry.active {
                ctx.render(Badge::make(text(ctx, "features-scope-enabled")).color(Color::Success))
            } else {
                ctx.render(Badge::make(text(ctx, "features-scope-disabled")).color(Color::Danger))
            };
            let reset = ctx.render(
                Button::make(text(ctx, "features-scope-reset"))
                    .ghost()
                    .size(Size::Sm)
                    .action(SCOPE_RESET.to_owned())
                    .arguments(vec![json!(item.name), json!(entry.scope)]),
            );
            let matched_label = match input {
                ScopeInput::Select(options) => options
                    .iter()
                    .find(|opt| opt.value == entry.scope)
                    .map(|opt| opt.label.as_str())
                    .filter(|label| *label != entry.scope),
                ScopeInput::CustomInput => None,
            };
            let mut info = HtmlDiv::new().class("kxed-features-scope-row-info");
            if let Some(label) = matched_label {
                info = info.child(
                    HtmlSpan::new()
                        .class("kxed-features-scope-label")
                        .child(Html::text(label)),
                );
            }
            info = info
                .child(
                    HtmlCode::new()
                        .class("kxed-features-key")
                        .child(Html::text(&entry.scope)),
                )
                .child(badge);
            list = list.child(
                HtmlDiv::new()
                    .class("kxed-features-scope-row")
                    .child(info)
                    .child(reset),
            );
        }
        panel = panel.child(list);
    }

    let submit = ctx.render(
        Button::make(text(ctx, "features-scope-save"))
            .color(Color::Primary)
            .size(Size::Sm)
            .extra_attribute("data-livecell-validate", "true")
            .action(SCOPE_SAVE.to_owned())
            .arguments(vec![json!(item.name)]),
    );
    let form = HtmlDiv::new()
        .class("kxed-features-scope-form")
        .data("livecell-validate-scope", "true")
        .child(
            HtmlP::new()
                .class("kxed-features-scope-form-title")
                .child(Html::text(&text(ctx, "features-scope-form-heading"))),
        )
        .child(
            HtmlDiv::new()
                .class("kxed-features-scope-form-fields")
                .child(ctx.render(scope_form_schema(ctx, input))),
        )
        .child(
            HtmlDiv::new()
                .class("kxed-features-scope-form-actions")
                .child(submit),
        );

    HtmlTr::new()
        .class("kxed-table-expanded-row")
        .child(
            HtmlTd::new()
                .class("kxed-table-expanded-cell")
                .colspan(3)
                .child(panel.child(form)),
        )
        .to_html()
}
