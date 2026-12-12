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
    let form_heading = text(ctx, "features-scope-form-heading");
    let form_fields = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
        ctx.render(scope_form_schema(ctx, input), sink);
    });
    let form_actions = kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
        ctx.render(
            Button::make(text(ctx, "features-scope-save"))
                .color(Color::Primary)
                .size(Size::Sm)
                .extra_attribute("data-livecell-validate", "true")
                .action(SCOPE_SAVE.to_owned())
                .arguments(vec![json!(item.name)]),
            sink,
        );
    });

    sink.render(kxed_view::view! {
        <tr class="kxed-table-expanded-row">
            <td class="kxed-table-expanded-cell" colspan="3">
                <div class="kxed-features-scope-panel">
                    @if load_error {
                        {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                            ctx.render(
                                Alert::warning(text(ctx, "features-scope-options-load-failed")),
                                sink,
                            );
                        })}
                    }
                    @if !item.scopes.is_empty() {
                        <div class="kxed-features-scope-list">
                            @for entry in &item.scopes key=entry.scope.as_str() {
                                <div class="kxed-features-scope-row">
                                    <div class="kxed-features-scope-row-info">
                                        @match match input {
                                            ScopeInput::Select(options) => options
                                                .iter()
                                                .find(|opt| opt.value == entry.scope)
                                                .map(|opt| opt.label.as_str())
                                                .filter(|label| *label != entry.scope),
                                            ScopeInput::CustomInput => None,
                                        } {
                                            Some(label) => {
                                                <span class="kxed-features-scope-label">{label}</span>
                                            },
                                            None => {},
                                        }
                                        <code class="kxed-features-key">{entry.scope.as_str()}</code>
                                        {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                                            if entry.active {
                                                ctx.render(
                                                    Badge::make(text(ctx, "features-scope-enabled"))
                                                        .color(Color::Success),
                                                    sink,
                                                );
                                            } else {
                                                ctx.render(
                                                    Badge::make(text(ctx, "features-scope-disabled"))
                                                        .color(Color::Danger),
                                                    sink,
                                                );
                                            }
                                        })}
                                    </div>
                                    {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                                        ctx.render(
                                            Button::make(text(ctx, "features-scope-reset"))
                                                .ghost()
                                                .size(Size::Sm)
                                                .action(SCOPE_RESET.to_owned())
                                                .arguments(vec![json!(item.name), json!(entry.scope)]),
                                            sink,
                                        );
                                    })}
                                </div>
                            }
                        </div>
                    }
                    <div class="kxed-features-scope-form" data-livecell-validate-scope="true">
                        <p class="kxed-features-scope-form-title">{form_heading.as_str()}</p>
                        <div class="kxed-features-scope-form-fields">{form_fields}</div>
                        <div class="kxed-features-scope-form-actions">{form_actions}</div>
                    </div>
                </div>
            </td>
        </tr>
    });
}
