//! 度量列：进度条与星级。两者都把数值取值渲染成图形，图形本身用纯 CSS 画，具体分值走 aria 值属性与无障碍文本，因此读屏软件读到的是数字而不是一串装饰。

use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::{Assets, AttrBag, AttrBagExt, Lazy, RenderSink};

/// 进度条列。取值按 `min`/`max` 归一成百分比写进 `--kxed-progress`，百分比由服务端算出且只含数字，不会把记录内容带进 inline style。
pub struct ProgressColumn {
    column: Column,
    minimum: f64,
    maximum: f64,
    value_label: Option<Closure<String>>,
    value_suffix: String,
    show_value: bool,
}

impl ProgressColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: measured(name),
            minimum: 0.0,
            maximum: 100.0,
            value_label: None,
            value_suffix: String::new(),
            show_value: false,
        }
    }

    /// 接在默认读数后面的单位，例如取值是百分比时写 `"%"`；设了 `value_label` 时读数以它为准，不追加单位。
    pub fn value_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.value_suffix = suffix.into();
        self
    }

    /// 进度条满格对应的取值，默认 100。
    pub fn maximum(mut self, maximum: f64) -> Self {
        self.maximum = maximum;
        self
    }

    /// 进度条空格对应的取值，默认 0。
    pub fn minimum(mut self, minimum: f64) -> Self {
        self.minimum = minimum;
        self
    }

    /// 进度条的读数文字，同时是 `aria-valuetext`。默认取列的展示文本。
    pub fn value_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.value_label = Some(label.into_closure());
        self
    }

    /// 在进度条旁边显示读数文字。
    pub fn with_value(mut self) -> Self {
        self.show_value = true;
        self
    }
}

impl TableColumn for ProgressColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let Some(value) = cell.number() else {
            cell.decorated(cell.display_text(), sink);
            return;
        };
        let text = match &self.value_label {
            Some(label) => label.get(cell.ctx()),
            None => format!("{}{}", cell.display_text(), self.value_suffix),
        };
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                let track_attrs = AttrBag::new()
                    .class(ElementKind::TABLE_PROGRESS.default_classes())
                    .role("progressbar")
                    .aria("label", cell.column().header_label(cell.ctx()))
                    .aria("valuemin", number_text(self.minimum))
                    .aria("valuemax", number_text(self.maximum))
                    .aria("valuenow", number_text(value))
                    .aria("valuetext", &text)
                    .attr(
                        "style",
                        format!(
                            "--kxed-progress:{}%",
                            number_text(ratio(value, self.minimum, self.maximum) * 100.0)
                        ),
                    );
                let bar_attrs =
                    AttrBag::new().class(ElementKind::TABLE_PROGRESS_BAR.default_classes());
                sink.buf.push_static("<span");
                track_attrs.write_to(sink.buf);
                sink.buf.push_static("><span");
                bar_attrs.write_to(sink.buf);
                sink.buf.push_static("></span></span>");
                if self.show_value {
                    let reading_attrs = AttrBag::new()
                        .class(ElementKind::TABLE_PROGRESS_VALUE.default_classes())
                        .aria("hidden", "true");
                    sink.buf.push_static("<span");
                    reading_attrs.write_to(sink.buf);
                    sink.buf.push_static(">");
                    sink.buf.push_escaped(&text);
                    sink.buf.push_static("</span>");
                }
            }),
            sink,
        );
    }
}

/// 星级列，只读。星形由 CSS 的 clip-path 画出，因此不依赖任何图标集，也不会因为字体缺字变成豆腐块。
pub struct RatingColumn {
    column: Column,
    stars: u32,
}

impl RatingColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: measured(name),
            stars: 5,
        }
    }

    /// 满分对应的星数，默认 5。取值 0 时退回纯文本，一个没有星的星级没有意义。
    pub fn stars(mut self, stars: u32) -> Self {
        self.stars = stars;
        self
    }
}

impl TableColumn for RatingColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let Some(value) = cell.number().filter(|_| self.stars > 0) else {
            cell.decorated(cell.display_text(), sink);
            return;
        };
        let filled = (value.round().max(0.0) as u32).min(self.stars);
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                let attrs = AttrBag::new()
                    .class(ElementKind::TABLE_RATING.default_classes())
                    .role("img")
                    .aria("label", format!("{} / {}", number_text(value), self.stars));
                sink.buf.push_static("<span");
                attrs.write_to(sink.buf);
                sink.buf.push_static(">");
                for index in 1..=self.stars {
                    let mut star =
                        AttrBag::new().class(ElementKind::TABLE_RATING_STAR.default_classes());
                    if index <= filled {
                        star = star.data("filled", "");
                    }
                    sink.buf.push_static("<span");
                    star.write_to(sink.buf);
                    sink.buf.push_static("></span>");
                }
                sink.buf.push_static("</span>");
            }),
            sink,
        );
    }
}

/// 度量列的列外壳：图形样式随列一起发布，页面因此不必手动引入这份 CSS。
fn measured(name: impl Into<String>) -> Column {
    let mut column = Column::new(name, ElementKind::TABLE_CELL);
    column.assets = Assets::default().styles([column_style()]);
    column
}

/// 归一到 0..=1。上下界相等或倒置时按空格处理，除以 0 会写出 NaN 的百分比。
fn ratio(value: f64, minimum: f64, maximum: f64) -> f64 {
    let span = maximum - minimum;
    if span <= 0.0 {
        return 0.0;
    }
    ((value - minimum) / span).clamp(0.0, 1.0)
}

/// 两位小数并去掉多余的零。非有限数在 `PreparedColumn::number` 就被挡掉，这里只处理上下界。
fn number_text(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let mut text = format!("{value:.2}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

column_builders!(ProgressColumn);
column_builders!(RatingColumn);
column_link_builders!(ProgressColumn);
column_link_builders!(RatingColumn);
