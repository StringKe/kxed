//! 范围覆写展开区与紧凑行内表单渲染（不生成 `.kxed-resource-form`，保持表格页全宽布局）。

use super::render::text;
use super::{SCOPE_RESET, SCOPE_SAVE};
use crate::features::FeatureSummary;
use kxed_livecell::elements::{HtmlCode, HtmlDiv, HtmlP, HtmlTd, HtmlTr, ToHtml};
use kxed_livecell::fly::sdui::{
    Badge, Button, Color, Html, PageLanguage, RenderCtx, Schema, SchemaRender, Size, TextInput,
    Toggle,
};
use serde_json::json;

pub(super) fn scope_form_schema(page: &impl PageLanguage) -> Schema {
    Schema::new()
        .component(
            TextInput::make("scope")
                .label(text(page, "features-field-scope"))
                .helper_text(text(page, "features-field-scope-help"))
                .required(),
        )
        .component(
            Toggle::make("active")
                .label(text(page, "features-field-active"))
                .helper_text(text(page, "features-field-active-help")),
        )
}

pub(super) fn render_expanded_row(ctx: &RenderCtx<'_>, item: &FeatureSummary) -> Html {
    let mut panel = HtmlDiv::new().class("kxed-features-scope-panel");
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
            list = list.child(
                HtmlDiv::new()
                    .class("kxed-features-scope-row")
                    .child(
                        HtmlDiv::new()
                            .class("kxed-features-scope-row-info")
                            .child(
                                HtmlCode::new()
                                    .class("kxed-features-key")
                                    .child(Html::text(&entry.scope)),
                            )
                            .child(badge),
                    )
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
                .child(ctx.render(scope_form_schema(ctx))),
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
