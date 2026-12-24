//! 跳转占位的正文形状。schema 是闭包，不能静态遍历，这里借一次收集渲染把分节、页签与字段按渲染顺序记成短描述，写进链接的 `data-kxed-skeleton`，由 `browser/dom/route-skeleton.ts` 画成占位。
//! 每一块是「字母 + 列数或页签数 + `:` 跨列」，容器后面跟 `(...)`；列数与跨列按 base、sm、md、lg 用 `.` 分隔，缺省的档留空，`s1..2(ia:..2)` 是 md 起两栏的分节，里面一个输入框和一个跨两栏的多行文本；字段字母后的 `+` 表示标签下带一行说明。

use super::{Closure, ClosureCtx};
use crate::sdui::layouts::GridColumns;
use crate::sdui::schema::ColumnSpan;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub(crate) type ShapeSink = Mutex<Shape>;

/// 字段与只读条目记满这么多就停：再往后已在首屏之外，占位看不到，链接属性也不必更长。
const LEAF_LIMIT: usize = 24;

#[derive(Default)]
pub(crate) struct Shape {
    text: String,
    leaves: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum Block {
    /// 带标题的分节或分组。
    Section,
    /// 不带标题的分节。
    Headless,
    /// 收起的分节，只露出标题。
    Folded,
    /// 只排列内容、自身没有外观的栅格或堆叠。
    Grid,
    /// 只读详情的条目栅格。
    Terms,
    /// 页签条加当前面板，数字是页签数。
    Tabs(usize),
    /// 步骤条加当前步骤，数字是步骤数。
    Steps(usize),
}

impl Block {
    pub(crate) const fn section(heading: bool, collapsible: bool, collapsed: bool) -> Self {
        if collapsed {
            Self::Folded
        } else if heading || collapsible {
            Self::Section
        } else {
            Self::Headless
        }
    }

    const fn code(self) -> char {
        match self {
            Self::Section => 's',
            Self::Headless => 'h',
            Self::Folded => 'c',
            Self::Grid => 'g',
            Self::Terms => 'l',
            Self::Tabs(_) => 't',
            Self::Steps(_) => 'w',
        }
    }
}

/// 字段按控件高度分档。
#[derive(Clone, Copy)]
pub(crate) enum Leaf {
    Input,
    Toggle,
    Area,
    Media,
    /// Markdown 与代码编辑器。
    Editor,
    Rich,
    Term,
}

impl Leaf {
    const fn code(self) -> char {
        match self {
            Self::Input => 'i',
            Self::Toggle => 'b',
            Self::Area => 'a',
            Self::Media => 'm',
            Self::Editor => 'e',
            Self::Rich => 'r',
            Self::Term => 'x',
        }
    }
}

impl<'a> ClosureCtx<'a> {
    /// 内容此刻不展示（折叠的分节、未选中的页签）时不进形状，字段收集照常。
    pub(crate) fn shaped_if(&self, shown: bool) -> Self {
        let mut ctx = *self;
        if !shown {
            ctx.shape = None;
        }
        ctx
    }

    /// Repeater、Builder 条目与动作弹窗里的字段在自己的 scope 下，由外层字段占位，不逐个记。
    fn shape_sink(&self) -> Option<&'a ShapeSink> {
        self.shape.filter(|_| self.scope.is_empty())
    }
}

fn lock(sink: &ShapeSink) -> MutexGuard<'_, Shape> {
    sink.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 容器正在渲染；落下时收尾。没有内容的栅格不留痕迹，只放了按钮的一行因此不占位。
pub(crate) struct Open<'a> {
    sink: Option<&'a ShapeSink>,
    start: usize,
    body: usize,
    keep: bool,
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        let Some(sink) = self.sink else { return };
        let mut shape = lock(sink);
        if self.keep || shape.text.len() > self.body {
            shape.text.push(')');
        } else {
            shape.text.truncate(self.start);
        }
    }
}

pub(crate) fn open<'a>(
    ctx: &ClosureCtx<'a>,
    block: Block,
    columns: &GridColumns,
    span: &ColumnSpan,
) -> Open<'a> {
    let sink = ctx
        .shape_sink()
        .filter(|sink| lock(sink).leaves < LEAF_LIMIT);
    let Some(sink) = sink else {
        return Open {
            sink: None,
            start: 0,
            body: 0,
            keep: false,
        };
    };
    let columns = match block {
        Block::Tabs(count) | Block::Steps(count) => count.to_string(),
        _ => steps(
            [
                &columns.base,
                &columns.small,
                &columns.medium,
                &columns.large,
            ],
            ctx,
        ),
    };
    let span = span_steps(span, ctx);
    let mut shape = lock(sink);
    let start = shape.text.len();
    shape.push(block.code(), &columns, &span);
    shape.text.push('(');
    Open {
        sink: Some(sink),
        start,
        body: shape.text.len(),
        keep: !matches!(block, Block::Grid),
    }
}

pub(crate) fn leaf(ctx: &ClosureCtx<'_>, leaf: Leaf, span: &ColumnSpan) {
    record(ctx, leaf, "", span);
}

/// 标签下带一行说明的字段，比同类字段高一行。
pub(crate) fn noted_leaf(ctx: &ClosureCtx<'_>, leaf: Leaf, span: &ColumnSpan) {
    record(ctx, leaf, "+", span);
}

fn record(ctx: &ClosureCtx<'_>, leaf: Leaf, note: &str, span: &ColumnSpan) {
    let Some(sink) = ctx.shape_sink() else {
        return;
    };
    let span = span_steps(span, ctx);
    let mut shape = lock(sink);
    if shape.leaves < LEAF_LIMIT {
        shape.leaves += 1;
        shape.push(leaf.code(), note, &span);
    }
}

impl Shape {
    fn push(&mut self, code: char, columns: &str, span: &str) {
        self.text.push(code);
        self.text.push_str(columns);
        if !span.is_empty() {
            self.text.push(':');
            self.text.push_str(span);
        }
    }
}

fn span_steps(span: &ColumnSpan, ctx: &ClosureCtx<'_>) -> String {
    if span.is_full(ctx) {
        return "full".to_owned();
    }
    steps([&span.base, &span.small, &span.medium, &span.large], ctx)
}

fn steps<T: ToString>(steps: [&Option<Closure<T>>; 4], ctx: &ClosureCtx<'_>) -> String {
    let steps = steps.map(|step| {
        step.as_ref()
            .map_or_else(String::new, |step| step.get(ctx).to_string())
    });
    steps.join(".").trim_end_matches('.').to_owned()
}

/// 以 `state` 为表单值或记录渲染一遍 `schema`，取回它的形状。
#[cfg(feature = "fly")]
pub(crate) fn of(schema: &crate::sdui::Schema, state: &serde_json::Value) -> String {
    let (errors, viewer) = Default::default();
    let (collector, sink) = (super::Collector::default(), ShapeSink::default());
    let operation = crate::sdui::RenderOperation::Direct;
    let ctx = ClosureCtx::for_render(&errors, state, &viewer, operation, false);
    let mut ctx = ctx.collecting_into(&collector);
    ctx.shape = Some(&sink);
    crate::sdui::render_to_string(|html| schema.render(&ctx, html));
    sink.into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .text
}

#[cfg(all(test, feature = "fly"))]
mod tests {
    use super::of;
    use crate::sdui::{
        ClosureCtx, Fieldset, FileUpload, Grid, Group, Repeater, RepeaterItem, RichText,
        RouteSkeleton, Schema, Section, Stack, Tab, Tabs, TextInput, Textarea, Toggle,
    };
    use serde_json::json;

    fn shape(schema: Schema) -> String {
        of(&schema, &json!({}))
    }

    #[test]
    fn sections_keep_their_columns_spans_and_field_heights() {
        let schema = Schema::new()
            .component(
                Section::make("Site")
                    .columns(1)
                    .columns_md(2)
                    .child(FileUpload::make("logo"))
                    .child(
                        Stack::make().schema(
                            Schema::new()
                                .component(TextInput::make("name").helper_text("Unique"))
                                .component(TextInput::make("url")),
                        ),
                    )
                    .child(Textarea::make("note").column_span_md(2)),
            )
            .component(
                Section::make("Text")
                    .without_heading()
                    .child(Toggle::make("on"))
                    .child(RichText::make("body")),
            )
            .component(Fieldset::make("More").child(TextInput::make("tag")));
        assert_eq!(shape(schema), "s1..2(mg(i+i)a:..2)h(br)s(i)");
    }

    #[test]
    fn only_what_the_first_paint_shows_is_recorded() {
        let schema = Schema::new()
            .component(Tabs::make("lang").tabs([
                Tab::make("en").schema(Schema::new().component(TextInput::make("en"))),
                Tab::make("hi").schema(Schema::new().component(Textarea::make("hi"))),
            ]))
            .component(
                Section::make("Folded")
                    .collapsed()
                    .child(TextInput::make("folded")),
            )
            .component(
                TextInput::make("market").visible(|ctx: &ClosureCtx<'_>| ctx.get("kind").is_some()),
            )
            .component(Group::make())
            .component(Grid::make(2).child(TextInput::make("last")));
        assert_eq!(shape(schema.clone()), "t2(i)c()g2(i)");
        assert_eq!(
            of(&schema, &json!({ "kind": "paid" })),
            "t2(i)c()ig2(i)",
            "conditional fields follow the initial form value"
        );
    }

    #[test]
    fn a_custom_form_page_declares_its_own_shape() {
        let schema =
            Schema::new().component(Section::make("Site").columns(2).child(Toggle::make("on")));
        assert_eq!(RouteSkeleton::form(&schema).token(), "form/s2(b)");
        assert_eq!(
            RouteSkeleton::form_with_tabs(4, &schema).token(),
            "form/p4s2(b)"
        );
    }

    #[test]
    fn a_repeater_is_one_block_and_long_forms_stop_past_the_first_screen() {
        let items = Schema::new().component(Repeater::make("lines").items([
            RepeaterItem::make("a").schema(Schema::new().component(TextInput::make("qty"))),
        ]));
        assert_eq!(shape(items), "a");
        let long = (0..40).fold(Schema::new(), |schema, index| {
            schema.component(TextInput::make(format!("f{index}")))
        });
        assert_eq!(shape(long).len(), super::LEAF_LIMIT);
    }
}
