use std::fmt::Write;

use nsh_core::{BorderStyle, Bounds, NodeId, Points, TextAlign, ViewKind, ViewStyle};

use super::{Document, Node};

type Rect = Bounds<Points>;

#[derive(Default)]
pub(super) struct Styles {
    pub outer: String,
    pub content: String,
}

pub(super) fn style(doc: &Document, node: &Node, children: &[NodeId]) -> Styles {
    let mut styles = Styles::default();
    let css = &mut styles.outer;
    if let Some(style) = &node.style {
        appearance(css, style);
    }
    if let Some(text) = &node.text {
        let align = match text.align {
            TextAlign::Auto if text.rtl => "right",
            TextAlign::Auto => "start",
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
            TextAlign::Justify => "justify",
        };
        let _ = write!(css, "text-align:{align};");
        if text.no_wrap {
            css.push_str("white-space:nowrap;overflow:hidden;text-overflow:ellipsis;");
        } else {
            css.push_str("white-space:pre-wrap;");
        }
        if text.max_lines > 0 {
            let _ = write!(
                css,
                "display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:{};overflow:hidden;",
                text.max_lines
            );
        }
    }
    let Some(frame) = node.frame else {
        return styles;
    };
    let w = frame.size.width.0;
    let h = frame.size.height.0;
    if (w == 0.0 && h == 0.0) && node.boundary().is_none() {
        css.push_str("display:none;");
    } else if node.kind == ViewKind::Image {
        if w > 0.0 && h > 0.0 {
            let _ = write!(css, "width:min(100%,{w}px);aspect-ratio:{w}/{h};");
        }
    } else if (children.is_empty() && node.kind == ViewKind::View)
        || matches!(
            node.kind,
            ViewKind::Input
                | ViewKind::Canvas
                | ViewKind::Native
                | ViewKind::WebView
                | ViewKind::Video
        )
    {
        if h > 0.0 {
            let _ = write!(css, "min-height:{h}px;");
        }
        if w > 0.0 && node.kind != ViewKind::Input {
            let _ = write!(css, "width:min(100%,{w}px);");
        }
    } else if !children.is_empty() && node.text.is_none() {
        let frames: Vec<_> = children
            .iter()
            .filter_map(|id| doc.nodes[id].frame)
            .filter(|f| f.size.width.0 > 0.0 && f.size.height.0 > 0.0)
            .collect();
        if node.boundary().is_some() {
            styles.content.push_str("box-sizing:border-box;");
            arrange(&mut styles.content, frame, &frames);
        } else {
            arrange(css, frame, &frames);
        }
    }
    styles
}

pub(super) fn field(css: &mut String, node: &Node) {
    let Some(frame) = node.frame else {
        return;
    };
    // InputContent 相对整个输入框，边框已由外层节点绘制。
    let border = node
        .style
        .as_ref()
        .map(|s| s.borders.widths)
        .unwrap_or_default();
    let height = (frame.size.height.0 - border.top.0 - border.bottom.0).max(0.0);
    let _ = write!(css, "height:{height}px;");
    if let Some(content) = node.input_content {
        let top = (content.origin.y.0 - border.top.0).max(0.0);
        let right = (frame.size.width.0 - right(&content) - border.right.0).max(0.0);
        let bottom = (frame.size.height.0 - bottom(&content) - border.bottom.0).max(0.0);
        let left = (content.origin.x.0 - border.left.0).max(0.0);
        let _ = write!(css, "padding:{top}px {right}px {bottom}px {left}px;");
    } else {
        css.push_str("padding:0;");
    }
}

fn appearance(css: &mut String, style: &ViewStyle) {
    if style.background_color.0 & 0xff != 0 {
        let _ = write!(css, "background-color:#{:08x};", style.background_color.0);
    }
    if style.opacity < 1.0 {
        let _ = write!(css, "opacity:{};", style.opacity);
    }
    if style.hidden {
        css.push_str("visibility:hidden;");
    }
    if style.border_radius.0 > 0.0 {
        let _ = write!(css, "border-radius:{}px;", style.border_radius.0);
    }
    let border = style.borders;
    let widths = border.widths;
    if [widths.top, widths.right, widths.bottom, widths.left]
        .iter()
        .any(|n| n.0 > 0.0)
    {
        let kind = match border.style {
            BorderStyle::Solid => "solid",
            BorderStyle::Dashed => "dashed",
            BorderStyle::Dotted => "dotted",
        };
        let _ = write!(
            css,
            "border-style:{kind};border-width:{}px {}px {}px {}px;border-color:",
            widths.top.0, widths.right.0, widths.bottom.0, widths.left.0
        );
        for color in border.colors {
            let _ = write!(css, "#{:08x} ", color.0);
        }
        css.push(';');
    }
}

fn right(rect: &Rect) -> f32 {
    rect.origin.x.0 + rect.size.width.0
}

fn bottom(rect: &Rect) -> f32 {
    rect.origin.y.0 + rect.size.height.0
}

// MountBatch 只有当前视口的矩形。首屏从相邻矩形估算行列与间距，让窄屏自然换行。
fn arrange(css: &mut String, frame: Rect, children: &[Rect]) {
    let Some(first) = children.first() else {
        return;
    };
    let width = frame.size.width.0;
    let height = frame.size.height.0;
    let mut left = first.origin.x.0;
    let mut top = first.origin.y.0;
    let mut end_x = right(first);
    let mut end_y = bottom(first);
    let mut x_gap = f32::INFINITY;
    let mut y_gap = f32::INFINITY;
    for pair in children.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        left = left.min(b.origin.x.0);
        top = top.min(b.origin.y.0);
        end_x = end_x.max(right(b));
        end_y = end_y.max(bottom(b));
        if b.origin.y.0 >= bottom(a) {
            y_gap = y_gap.min(b.origin.y.0 - bottom(a));
        } else if a.origin.y.0 < bottom(b) {
            let gap = (b.origin.x.0 - right(a)).max(a.origin.x.0 - right(b));
            if gap >= 0.0 {
                x_gap = x_gap.min(gap);
            }
        }
    }
    let right_gap = width - end_x;
    let bottom_gap = height - end_y;
    let centered = (left - right_gap).abs() < 1.0 && left > 0.0;
    let horizontal = x_gap.is_finite();
    if horizontal && y_gap.is_finite() {
        let basis = first.size.width.0;
        let _ = write!(
            css,
            "display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,{basis}px),1fr));"
        );
    } else if horizontal {
        css.push_str("display:flex;flex-flow:row wrap;align-items:center;");
        if centered {
            css.push_str("justify-content:center;");
        } else if x_gap > width * 0.2 {
            css.push_str("justify-content:space-between;");
            x_gap = 0.0;
        }
    } else {
        css.push_str("display:flex;flex-direction:column;");
        if centered
            && children
                .iter()
                .all(|f| (f.origin.x.0 + right(f) - width).abs() < 1.0)
            && (first.size.width.0 < width * 0.8 || children.len() > 1 && first.origin.x.0 != left)
        {
            css.push_str("align-items:center;");
        }
    }
    if x_gap.is_finite() && x_gap > 0.0 {
        let _ = write!(css, "column-gap:min(10vw,{x_gap}px);");
    }
    if y_gap.is_finite() && y_gap > 0.0 {
        let _ = write!(css, "row-gap:{y_gap}px;");
    }
    let inset = if horizontal && centered {
        0.0
    } else {
        left.min(right_gap).max(0.0)
    };
    let before = top.max(0.0);
    let after = bottom_gap.clamp(0.0, before);
    let _ = write!(css, "padding:{before}px min(8vw,{inset}px) {after}px;");
}
