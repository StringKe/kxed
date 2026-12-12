//! 范围覆写展开区与紧凑行内表单渲染（不生成 `.kxed-resource-form`，保持表格页全宽布局）。

use super::render::text;
use super::{SCOPE_RESET, SCOPE_SAVE};
use crate::settings::{FeatureSummary, ScopeOption};
use kxed_livecell::fly::sdui::{
    Alert, Badge, Button, Color, PageLanguage, RenderCtx, RenderSink, Schema, SchemaRender, Select,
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
    sink: &mut RenderSink<'_>,
) {
    sink.buf.push_static(
        r#"<tr class="kxed-table-expanded-row"><td class="kxed-table-expanded-cell" colspan="3"><div class="kxed-features-scope-panel">"#,
    );
    if load_error {
        ctx.render(
            Alert::warning(text(ctx, "features-scope-options-load-failed")),
            sink,
        );
    }
    if !item.scopes.is_empty() {
        sink.buf
            .push_static(r#"<div class="kxed-features-scope-list">"#);
        for entry in &item.scopes {
            let matched_label = match input {
                ScopeInput::Select(options) => options
                    .iter()
                    .find(|opt| opt.value == entry.scope)
                    .map(|opt| opt.label.as_str())
                    .filter(|label| *label != entry.scope),
                ScopeInput::CustomInput => None,
            };
            sink.buf.push_static(
                r#"<div class="kxed-features-scope-row"><div class="kxed-features-scope-row-info">"#,
            );
            if let Some(label) = matched_label {
                sink.buf
                    .push_static(r#"<span class="kxed-features-scope-label">"#);
                sink.buf.push_escaped(label);
                sink.buf.push_static("</span>");
            }
            sink.buf.push_static(r#"<code class="kxed-features-key">"#);
            sink.buf.push_escaped(&entry.scope);
            sink.buf.push_static("</code>");
            if entry.active {
                ctx.render(
                    Badge::make(text(ctx, "features-scope-enabled")).color(Color::Success),
                    sink,
                );
            } else {
                ctx.render(
                    Badge::make(text(ctx, "features-scope-disabled")).color(Color::Danger),
                    sink,
                );
            }
            sink.buf.push_static("</div>");
            ctx.render(
                Button::make(text(ctx, "features-scope-reset"))
                    .ghost()
                    .size(Size::Sm)
                    .action(SCOPE_RESET.to_owned())
                    .arguments(vec![json!(item.name), json!(entry.scope)]),
                sink,
            );
            sink.buf.push_static("</div>");
        }
        sink.buf.push_static("</div>");
    }

    sink.buf.push_static(
        r#"<div class="kxed-features-scope-form" data-livecell-validate-scope="true"><p class="kxed-features-scope-form-title">"#,
    );
    sink.buf
        .push_escaped(&text(ctx, "features-scope-form-heading"));
    sink.buf
        .push_static(r#"</p><div class="kxed-features-scope-form-fields">"#);
    ctx.render(scope_form_schema(ctx, input), sink);
    sink.buf
        .push_static(r#"</div><div class="kxed-features-scope-form-actions">"#);
    ctx.render(
        Button::make(text(ctx, "features-scope-save"))
            .color(Color::Primary)
            .size(Size::Sm)
            .extra_attribute("data-livecell-validate", "true")
            .action(SCOPE_SAVE.to_owned())
            .arguments(vec![json!(item.name)]),
        sink,
    );
    sink.buf.push_static("</div></div></div></td></tr>");
}
