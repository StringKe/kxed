//! `ElementKind` 本体。内置槽位表按渲染域分布在相邻 module 的 `impl ElementKind` 块里。

/// 主题槽位：渲染位点对应的一串默认 CSS class，不是字段类型，也不参与分派。
/// 内置槽位是相邻 module 里的关联常量；第三方组件用 `new` 或 `input_control` 声明自己的槽位，
/// 主题只需为新 class 补样式，不必改动本类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ElementKind {
    classes: &'static str,
    input_base: bool,
}

impl ElementKind {
    /// 声明一个不叠加基类的槽位，容器、装饰与非输入控件用它。
    pub const fn new(classes: &'static str) -> Self {
        Self {
            classes,
            input_base: false,
        }
    }

    /// 声明一个输入控件槽位：`Field::new` 会先写入 `ElementKind::INPUT` 的 class 再写入自己的，
    /// 因此自定义输入字段能拿到与内置 `TEXT_INPUT` 相同的 kxed-input 基础样式。
    pub const fn input_control(classes: &'static str) -> Self {
        Self {
            classes,
            input_base: true,
        }
    }

    /// 槽位自身的 class 串，不含 `ElementKind::INPUT` 基类。
    pub const fn default_classes(self) -> &'static str {
        self.classes
    }

    /// 是否为输入控件槽位，决定 `Field::new` 是否叠加 kxed-input 基类。
    pub const fn has_input_base(self) -> bool {
        self.input_base
    }
}
