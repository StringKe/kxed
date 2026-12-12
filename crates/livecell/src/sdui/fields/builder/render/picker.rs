use super::super::{BlockPlan, Builder, BuilderBlock, BuilderType};
use crate::sdui::fields::encode_action_params;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{view, Lazy, PreEscaped, RenderSink, RenderSsr};
use serde_json::json;

impl Builder {
    /// picker 是一排平铺按钮。图标先于文字，两者共用同一个按钮，因此没有多列排布可言。
    pub(super) fn render_picker(
        &self,
        plan: &BlockPlan,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if self.block_types().is_empty() {
            return;
        }
        let add = self.add_name(ctx);
        let target = &plan.target;
        let types_class = ElementKind::BUILDER_TYPES.default_classes();
        let icon_class = ElementKind::BUILDER_ICON.default_classes();
        let buttons: Vec<_> = self
            .block_types()
            .iter()
            .map(|block_type| {
                let kind = block_type.name.get(ctx);
                let params = if add.starts_with("$field.") {
                    json!([target, kind])
                } else {
                    json!([kind])
                };
                let label = block_type.label.get(ctx);
                let icon_html = block_type.icon.as_ref().map(|icon| icon.get(ctx));
                (encode_action_params(&params), label, icon_html)
            })
            .collect();
        let add_ref = add.as_str();
        sink.render(view! {
            <div class=types_class>
                @for (idx, (params, label, icon_html)) in buttons.iter().enumerate() key=idx {
                    <button
                        type="button"
                        data-livecell-click=add_ref
                        data-livecell-params=params.as_str()
                    >
                        @match icon_html {
                            Some(icon_html) => {
                                <span class=icon_class aria-hidden="true">
                                    {Lazy::new(|s: &mut RenderSink<'_>| icon_html.render_to(s))}
                                </span>
                            },
                            None => {},
                        }
                        {label.as_str()}
                    </button>
                }
            </div>
        });
    }

    /// 标题取第一个非空候选：块级声明 -> Builder 级动态兜底 -> 类型 label -> kind。
    /// 类型 label 排在动态兜底之后，否则一条静态类型名会永远挡住按内容取名。
    pub(super) fn block_title(
        &self,
        block: &BuilderBlock,
        kind: &str,
        ctx: &ClosureCtx<'_>,
    ) -> String {
        let declared = self
            .declared_type(kind, ctx)
            .map(|block_type| block_type.label.clone());
        let title = [
            block.label.as_ref(),
            self.block_label.as_ref(),
            declared.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|label| label.get(ctx))
        .find(|text| !text.is_empty());
        title.unwrap_or_else(|| kind.to_string())
    }

    pub(super) fn block_icon(
        &self,
        block: &BuilderBlock,
        kind: &str,
        ctx: &ClosureCtx<'_>,
    ) -> Option<Closure<PreEscaped<String>>> {
        block.icon.clone().or_else(|| {
            self.declared_type(kind, ctx)
                .and_then(|block_type| block_type.icon.clone())
        })
    }

    pub(super) fn block_preview(
        &self,
        block: &BuilderBlock,
        kind: &str,
        ctx: &ClosureCtx<'_>,
    ) -> Option<Closure<PreEscaped<String>>> {
        block.preview.clone().or_else(|| {
            self.declared_type(kind, ctx)
                .and_then(|block_type| block_type.preview.clone())
        })
    }

    fn declared_type(&self, kind: &str, ctx: &ClosureCtx<'_>) -> Option<&BuilderType> {
        self.block_types()
            .iter()
            .find(|block_type| block_type.name.get(ctx) == kind)
    }
}
