//! 图表坐标计算。取值到 viewBox 坐标的映射全部收在这里，四种图形共用同一套边界规则：
//! 非有限取值不参与定界，跨度为零时撑开一个单位，归一化结果一律夹在 0..1。

/// 一组取值的上下界。`NaN` 会污染任何比较，定界时先被过滤掉。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    min: f64,
    max: f64,
}

impl Bounds {
    pub const fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }

    /// 只有一个有限取值都没有时返回 `None`，调用方据此渲染空态说明而不是空 SVG。
    pub fn of(values: impl IntoIterator<Item = f64>) -> Option<Self> {
        let mut bounds: Option<Self> = None;
        for value in values.into_iter().filter(|value| value.is_finite()) {
            bounds = Some(match bounds {
                Some(found) => Self::new(found.min.min(value), found.max.max(value)),
                None => Self::new(value, value),
            });
        }
        bounds
    }

    /// 把 0 纳入范围。柱与面积从基线画起，基线不在范围里图形就没有落脚点。
    pub fn including_zero(self) -> Self {
        Self::new(self.min.min(0.0), self.max.max(0.0))
    }

    /// 上下界相等时撑开一个单位。跨度为零会让所有取值压在同一条线上并触发除零。
    pub fn padded(self) -> Self {
        let span = self.max - self.min;
        if span.is_finite() && span > 0.0 {
            return self;
        }
        Self::new(self.min - 1.0, self.max + 1.0)
    }

    pub const fn min(self) -> f64 {
        self.min
    }

    pub const fn max(self) -> f64 {
        self.max
    }

    pub fn span(self) -> f64 {
        self.max - self.min
    }

    /// 归一化到 0..1。跨度非有限（两端都是极大值）时退回中线，
    /// 让极端数据画出一条居中的平线而不是 NaN 坐标。
    pub fn ratio(self, value: f64) -> f64 {
        let span = self.span();
        if !span.is_finite() || span <= 0.0 {
            return 0.5;
        }
        let ratio = (value - self.min) / span;
        if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.5
        }
    }
}

/// 绘图矩形：viewBox 尺寸、四周留白与取值范围。所有坐标都落在留白内侧，
/// 刻度文字因此有固定的落笔位置，不必二次测量。
#[derive(Clone, Copy, Debug)]
pub struct Plot {
    width: f64,
    height: f64,
    inset_left: f64,
    inset_top: f64,
    inset_right: f64,
    inset_bottom: f64,
    bounds: Bounds,
}

impl Plot {
    pub const fn new(width: f64, height: f64, bounds: Bounds) -> Self {
        Self {
            width,
            height,
            inset_left: 0.0,
            inset_top: 0.0,
            inset_right: 0.0,
            inset_bottom: 0.0,
            bounds,
        }
    }

    pub fn with_insets(mut self, left: f64, top: f64, right: f64, bottom: f64) -> Self {
        self.inset_left = left;
        self.inset_top = top;
        self.inset_right = right;
        self.inset_bottom = bottom;
        self
    }

    pub const fn width(&self) -> f64 {
        self.width
    }

    pub const fn height(&self) -> f64 {
        self.height
    }

    pub const fn bounds(&self) -> Bounds {
        self.bounds
    }

    pub const fn left(&self) -> f64 {
        self.inset_left
    }

    pub const fn top(&self) -> f64 {
        self.inset_top
    }

    pub fn right(&self) -> f64 {
        self.width - self.inset_right
    }

    pub fn bottom(&self) -> f64 {
        self.height - self.inset_bottom
    }

    /// 留白吃掉整个宽度时退回 0，负宽度会让所有横坐标反向。
    pub fn inner_width(&self) -> f64 {
        (self.right() - self.left()).max(0.0)
    }

    pub fn inner_height(&self) -> f64 {
        (self.bottom() - self.top()).max(0.0)
    }

    /// 第 `index` 个刻度的中心横坐标。单点没有跨度，落在绘图区中线上。
    pub fn x(&self, index: usize, count: usize) -> f64 {
        if count <= 1 {
            return self.left() + self.inner_width() / 2.0;
        }
        let step = self.inner_width() / (count - 1) as f64;
        self.left() + step * index.min(count - 1) as f64
    }

    /// 第 `index` 个刻度的带宽区间 `(起点, 宽度)`。柱状图在带宽内再切分多条序列。
    pub fn band(&self, index: usize, count: usize) -> (f64, f64) {
        if count == 0 {
            return (self.left(), self.inner_width());
        }
        let width = self.inner_width() / count as f64;
        (self.left() + width * index.min(count - 1) as f64, width)
    }

    pub fn y(&self, value: f64) -> f64 {
        self.bottom() - self.bounds.ratio(value) * self.inner_height()
    }

    /// 基线纵坐标。0 落在范围内时取 0，否则贴住最近的一端。
    pub fn baseline(&self) -> f64 {
        self.y(0.0)
    }
}
