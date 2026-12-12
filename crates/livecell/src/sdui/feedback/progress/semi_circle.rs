//! SemiCircleProgress：半圆进度。弧线用端点坐标直接写成 `<path>` 的 `A` 命令，朝向与填充方向只改变端点与 sweep 标志，不需要旋转或镜像变换。

use crate::sdui::feedback::{clamp_percent, progress_style};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure};
use crate::sdui::widgets::svg_number;
use crate::sdui::{push_style, Lazy, RenderSink, RenderSsr};
use std::f64::consts::PI;

const WIDTH: f64 = 100.0;
const CENTER: f64 = WIDTH / 2.0;
const HEIGHT: f64 = WIDTH / 2.0;
const MAX_THICKNESS: u8 = 25;
const MIN_SIZE: u16 = 40;
const MAX_SIZE: u16 = 800;
const FONT_SIZE: f64 = 14.0;
/// 贴边标签的基线与直径之间的距离，文字不压住弧线端点。
const EDGE_GAP: f64 = 2.0;

/// 弧线朝向。`Up` 是拱形，直径在下；`Down` 是碗形，直径在上。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SemiCircleOrientation {
    #[default]
    Up,
    Down,
}

/// 标签位置。`Bottom` 贴着直径一侧，`Center` 在半圆内部的中部。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SemiCircleLabelPosition {
    #[default]
    Bottom,
    Center,
}

pub struct SemiCircleProgress {
    value: Closure<f64>,
    label: Closure<String>,
    text: Option<Closure<String>>,
    label_position: SemiCircleLabelPosition,
    orientation: SemiCircleOrientation,
    right_to_left: bool,
    fill: Color,
    empty: Option<Color>,
    thickness: u8,
    size: u16,
}

impl SemiCircleProgress {
    pub fn make(value: impl IntoClosure<f64>) -> Self {
        Self {
            value: value.into_closure(),
            label: crate::sdui::i18n::msg("sdui-progress"),
            text: None,
            label_position: SemiCircleLabelPosition::Bottom,
            orientation: SemiCircleOrientation::Up,
            right_to_left: false,
            fill: Color::Primary,
            empty: None,
            thickness: 8,
            size: 200,
        }
    }

    /// 可访问名，默认 `Progress`。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    /// 画在半圆里的可见文字，同时是 `aria-valuetext`。缺省时画夹过的百分比，孤立的弧读不出数值。
    pub fn text(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    pub fn label_position(mut self, position: SemiCircleLabelPosition) -> Self {
        self.label_position = position;
        self
    }

    pub fn orientation(mut self, orientation: SemiCircleOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// 从右端开始填充。
    pub fn right_to_left(mut self) -> Self {
        self.right_to_left = true;
        self
    }

    pub fn fill_color(mut self, color: Color) -> Self {
        self.fill = color;
        self
    }

    /// 未填充段的颜色，缺省是主题的 subtle 色。
    pub fn empty_color(mut self, color: Color) -> Self {
        self.empty = Some(color);
        self
    }

    /// 线宽，viewBox 宽度 100 下的单位，夹在 `1..=25`。
    pub fn thickness(mut self, thickness: u8) -> Self {
        self.thickness = thickness.clamp(1, MAX_THICKNESS);
        self
    }

    /// 显示宽度（CSS 像素），夹在 `40..=800`，高度按半圆比例跟随。
    pub fn width(mut self, width: u16) -> Self {
        self.size = width.clamp(MIN_SIZE, MAX_SIZE);
        self
    }

    fn up(&self) -> bool {
        self.orientation == SemiCircleOrientation::Up
    }

    fn radius(&self) -> f64 {
        (CENTER - f64::from(self.thickness) / 2.0).max(1.0)
    }

    fn center_y(&self) -> f64 {
        if self.up() {
            HEIGHT
        } else {
            0.0
        }
    }

    /// 填充比例 `fraction` 处的弧上坐标。0 在起点端，1 在另一端。
    fn point(&self, fraction: f64) -> (f64, f64) {
        let angle = PI * (1.0 - fraction);
        let (dx, dy) = (self.radius() * angle.cos(), self.radius() * angle.sin());
        let x = if self.right_to_left {
            CENTER - dx
        } else {
            CENTER + dx
        };
        let y = if self.up() {
            self.center_y() - dy
        } else {
            self.center_y() + dy
        };
        (x, y)
    }

    /// 从起点端画到 `fraction`。拱形从左往右是顺时针，碗形或从右填充时方向相反，两者同时成立又回到顺时针。
    fn path(&self, fraction: f64) -> String {
        let (x0, y0) = self.point(0.0);
        let (x1, y1) = self.point(fraction);
        let sweep = u8::from(self.up() != self.right_to_left);
        format!(
            "M {} {} A {r} {r} 0 0 {sweep} {} {}",
            svg_number(x0),
            svg_number(y0),
            svg_number(x1),
            svg_number(y1),
            r = svg_number(self.radius()),
        )
    }

    fn label_y(&self) -> f64 {
        let inset = match self.label_position {
            SemiCircleLabelPosition::Bottom => EDGE_GAP,
            SemiCircleLabelPosition::Center => self.radius() / 2.0 - FONT_SIZE / 3.0,
        };
        if self.up() {
            self.center_y() - inset
        } else {
            self.center_y() + inset + FONT_SIZE * 0.75
        }
    }

    fn render_figure(&self, percent: f64, text: Option<&str>, sink: &mut RenderSink<'_>) {
        let view_box = format!("0 0 {} {}", svg_number(WIDTH), svg_number(HEIGHT));
        let stroke_width = svg_number(f64::from(self.thickness));
        let rail_d = self.path(1.0);
        let rail_class = match self.empty {
            Some(empty) => format!("kxed-progress-rail {}", empty.class()),
            None => "kxed-progress-rail".to_owned(),
        };
        let rail_style = self
            .empty
            .map(|empty| format!("stroke:{}", empty.css_var()));
        let arc_d = (percent > 0.0).then(|| self.path(percent / 100.0));
        let arc_class = format!("kxed-progress-arc {}", self.fill.class());
        let text_x = svg_number(CENTER);
        let text_y = svg_number(self.label_y());
        let font_size = svg_number(FONT_SIZE);
        let arc_class_ref = arc_class.as_str();
        let text_x_ref = text_x.as_str();
        let text_y_ref = text_y.as_str();
        let font_size_ref = font_size.as_str();
        crate::view! {
            <svg
                class="kxed-semi-circle-progress-svg"
                xmlns="http://www.w3.org/2000/svg"
                viewBox={view_box.as_str()}
                style="display:block;width:100%;height:auto"
                stroke-width={stroke_width.as_str()}
                aria-hidden="true"
                focusable="false"
            >
                <path class={rail_class.as_str()} d={rail_d.as_str()} fill="none" style=rail_style></path>
                @if let Some(ref arc_d) = arc_d {
                    <path class={arc_class_ref} d={arc_d.as_str()} fill="none"></path>
                }
                @if let Some(text) = text {
                    <text
                        class="kxed-semi-circle-progress-label"
                        x={text_x_ref}
                        y={text_y_ref}
                        text-anchor="middle"
                        font-size={font_size_ref}
                        fill="currentcolor"
                    >{text}</text>
                }
            </svg>
        }
        .render_to(sink);
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let percent = clamp_percent(self.value.get(ctx));
        let text = self.text.as_ref().map(|text| text.get(ctx));
        let value_text = text
            .clone()
            .unwrap_or_else(|| format!("{}%", svg_number(percent)));
        let orientation = if self.up() { "up" } else { "down" };
        let style = format!("display:inline-block;max-width:100%;width:{}px", self.size);
        let label = self.label.get(ctx);
        let valuenow = svg_number(percent);
        let value_text_ref = value_text.as_str();
        let figure = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_figure(percent, Some(value_text_ref), s);
        });
        crate::view! {
            <div
                class="kxed-semi-circle-progress"
                data-orientation={orientation}
                style={style.as_str()}
                role="progressbar"
                aria-label={label.as_str()}
                aria-valuemin="0"
                aria-valuemax="100"
                aria-valuenow={valuenow.as_str()}
                aria-valuetext={value_text_ref}
            >{figure}</div>
        }
        .render_to(sink);
        push_style(sink, progress_style());
    }
}

crate::sdui::schema::impl_schema_render!(SemiCircleProgress);
