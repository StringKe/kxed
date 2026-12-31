//! 跳转占位的正文形状。schema 是闭包，不能静态遍历，这里借一次收集渲染把分节、页签与字段按渲染顺序记成短描述，写进链接的 `data-kxed-skeleton`，由 `web/src/runtime/ui/route-skeleton.ts` 画成占位。
//! 每一块是「字母 + 外观记号 + 列数或页签数 + `:` 跨列」，外观记号 `-` 是 plain、`_` 是 filled、`~` 是 compact，缺省不写；容器后面跟 `(...)`；列数与跨列按 base、sm、md、lg 用 `.` 分隔，缺省的档留空，`s1..2(ia:..2)` 是 md 起两栏的分节，里面一个输入框和一个跨两栏的多行文本；字段字母后的 `+` 表示标签下带一行说明。
//! `!s` 与 `!d` 不画东西，只说明所在栅格里还有没展示的分组（`s`）或带外观的折叠面板、条目组（`d`）：表单样式用 `:has()` 按后代判断要不要画纸面、退回缩进，收起的内容和 Repeater 条目里的分组同样算数。

mod titled;

pub(crate) use titled::observe_titled_blocks;

use super::{Closure, ClosureCtx};
use crate::sdui::layouts::GridColumns;
use crate::sdui::schema::{ColumnSpan, Surface};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// 形状的写入口。`shown` 为假时所在内容此刻不展示，只记分组记号。
#[derive(Clone, Copy)]
pub(crate) struct ShapeSink<'a> {
    shape: &'a Mutex<Shape>,
    shown: bool,
}

/// 字段与只读条目记满这么多就停：再往后已在首屏之外，占位看不到，链接属性也不必更长。
const LEAF_LIMIT: usize = 24;

#[derive(Default)]
pub(crate) struct Shape {
    text: String,
    leaves: usize,
    /// 正在渲染的容器，由外到内。
    open: Vec<Block>,
}

#[derive(Clone, Copy)]
pub(crate) enum Block {
    /// 带标题的分节。
    Section,
    /// 带标题的字段组。
    Fieldset,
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
    /// 折叠面板组。
    Panels,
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
            Self::Fieldset => 'f',
            Self::Headless => 'h',
            Self::Folded => 'c',
            Self::Grid => 'g',
            Self::Terms => 'l',
            Self::Tabs(_) => 't',
            Self::Steps(_) => 'w',
            Self::Panels => 'd',
        }
    }

    /// 没展示时留在栅格里的记号；栅格自身和 plain 的折叠面板、条目组不影响表单样式。
    const fn mark(self, surface: Surface) -> Option<&'static str> {
        match (self, surface) {
            (Self::Grid, _) | (Self::Panels | Self::Terms, Surface::Plain) => None,
            (Self::Panels | Self::Terms, _) => Some("!d"),
            _ => Some("!s"),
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
    /// 每个条目是一个区块的 Repeater，记成带标题的分节。
    Sections,
}

impl Leaf {
    const fn code(self) -> char {
        match self {
            Self::Input | Self::Sections => 'i',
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
    /// 内容此刻不展示（折叠的分节、未选中的页签）时字段不进形状，分组只留记号，字段收集照常。
    pub(crate) fn shaped_if(&self, shown: bool) -> Self {
        let mut ctx = *self;
        if let Some(sink) = &mut ctx.shape {
            sink.shown &= shown;
        }
        ctx
    }

    /// Repeater、Builder 条目与动作弹窗里的字段在自己的 scope 下，由外层字段占位，不逐个记。
    fn shape_sink(&self) -> Option<&'a Mutex<Shape>> {
        let sink = self.shape?;
        (sink.shown && self.scope.is_empty()).then_some(sink.shape)
    }
}

fn lock(shape: &Mutex<Shape>) -> MutexGuard<'_, Shape> {
    shape.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 容器正在渲染；落下时收尾。没有内容的栅格不留痕迹，只放了按钮的一行因此不占位。
pub(crate) struct Open<'a> {
    sink: Option<&'a Mutex<Shape>>,
    start: usize,
    body: usize,
    keep: bool,
    _level: titled::Level,
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        let Some(sink) = self.sink else { return };
        let mut shape = lock(sink);
        shape.open.pop();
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
    open_as(ctx, block, (Surface::Auto, false), columns, span)
}

/// 自带外观的容器，`look` 是外观与是否 compact：两者决定内边距，也就决定字段的左缘。
/// 字段记满之后容器照记：表单有没有分节决定整张表单的缩进，分节排得再靠后也算。
pub(crate) fn open_as<'a>(
    ctx: &ClosureCtx<'a>,
    block: Block,
    look: (Surface, bool),
    columns: &GridColumns,
    span: &ColumnSpan,
) -> Open<'a> {
    let level = titled::enter(ctx, block, look);
    let Some(sink) = ctx.shape_sink() else {
        if let (Some(sink), Some(mark)) = (ctx.shape, block.mark(look.0)) {
            lock(sink.shape).mark(mark);
        }
        return Open {
            sink: None,
            start: 0,
            body: 0,
            keep: false,
            _level: level,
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
    let surface = match look.0 {
        // Separated 的每一块与带框面板同样的左右内边距，占位按带框画即可对齐。
        Surface::Auto | Surface::Card | Surface::Separated => "",
        Surface::Plain => "-",
        Surface::Filled => "_",
    };
    let compact = if look.1 { "~" } else { "" };
    let span = span_steps(span, ctx);
    let mut shape = lock(sink);
    let start = shape.text.len();
    shape.push(block.code(), &format!("{surface}{compact}{columns}"), &span);
    shape.text.push('(');
    shape.open.push(block);
    Open {
        sink: Some(sink),
        start,
        body: shape.text.len(),
        keep: !matches!(block, Block::Grid),
        _level: level,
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
    if matches!(leaf, Leaf::Sections) {
        // 条目数随数据变，固定按两块记：增删条目时表单的排法不跟着换。
        for _ in 0..2 {
            let look = (Surface::Auto, false);
            let _block = open_as(ctx, Block::Section, look, &GridColumns::default(), span);
            record(ctx, Leaf::Input, "", &ColumnSpan::default());
        }
        return;
    }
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
    /// 只有表单顶层的栅格按后代判断，里面已画出分组的不必再说明。同一记号通常只写一次，隔着子栅格会重复，不影响画面。
    fn mark(&mut self, mark: &str) {
        let bare = |block: &Block| matches!(block, Block::Grid | Block::Panels | Block::Terms);
        if !matches!(self.open.first(), Some(Block::Grid)) || !self.open.iter().all(bare) {
            return;
        }
        let body = self.text.rfind('(').unwrap_or_default();
        if !self.text[body..].contains(mark) {
            self.text.push_str(mark);
        }
    }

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
    let shape = Mutex::<Shape>::default();
    let operation = crate::sdui::RenderOperation::Direct;
    let mut ctx =
        ClosureCtx::for_render(&errors, state, &viewer, operation, false).with_defaults_merged();
    ctx.shape = Some(ShapeSink {
        shape: &shape,
        shown: true,
    });
    crate::sdui::render_to_string(|html| schema.render(&ctx, html));
    shape
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .text
}

#[cfg(all(test, feature = "fly"))]
mod tests;
