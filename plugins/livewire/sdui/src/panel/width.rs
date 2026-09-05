//! 内容区最大宽度。档位是语义名而不是刻度表：主题改一处 `--kxed-content-max`
//! 就能整体调宽，页面不必换 class，也不需要为每个宽度各写一条 utility。

/// 内容区宽度档位。内置四档是下面的关联常量，产品用 `custom` 注册自己的档位，
/// 主题只需为新的 `data-kxed-content` 取值补样式，不必改动本类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContentWidth {
    name: &'static str,
    max: &'static str,
}

impl ContentWidth {
    /// 注册一个宽度档位。`max` 会原样写进 inline style 的 `--kxed-content-max`，
    /// 取值来自主题作者的固定字面量，不经用户输入，因此不再过滤。
    pub const fn custom(name: &'static str, max: &'static str) -> Self {
        Self { name, max }
    }

    /// 档位语义名，写成 `data-kxed-content` 供主题按档位覆盖。
    pub const fn name(self) -> &'static str {
        self.name
    }

    /// `--kxed-content-max` 的取值。`none` 表示不限宽。
    pub const fn max(self) -> &'static str {
        self.max
    }

    /// 写在面板根节点上的 inline style 声明。
    pub fn style(self) -> String {
        format!("--kxed-content-max:{}", self.max)
    }
}

/// 内置档位：正文可读宽度、常规后台表单、宽表格与铺满。
/// 常量名保持 PascalCase，与 `Color` 的语义常量写法一致。
#[allow(non_upper_case_globals)]
impl ContentWidth {
    pub const Narrow: Self = Self::custom("narrow", "48rem");
    pub const Normal: Self = Self::custom("normal", "72rem");
    pub const Wide: Self = Self::custom("wide", "96rem");
    pub const Full: Self = Self::custom("full", "none");
}

impl Default for ContentWidth {
    fn default() -> Self {
        Self::Normal
    }
}

#[cfg(test)]
mod tests {
    use super::ContentWidth;

    #[test]
    fn width_tiers_carry_a_semantic_name_and_a_css_value() {
        assert_eq!(ContentWidth::default(), ContentWidth::Normal);
        assert_eq!(ContentWidth::Narrow.name(), "narrow");
        assert_eq!(ContentWidth::Full.style(), "--kxed-content-max:none");
        assert_eq!(
            ContentWidth::custom("prose", "65ch").style(),
            "--kxed-content-max:65ch"
        );
    }
}
