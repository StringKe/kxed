//! 取值 builder：水合钩子、展示格式化与提交面转换。

/// 生成 `format_state_using`、`after_state_hydrated` 与 dehydration builder。`value()` 声明的只是 store 缺席时的 default，格式化必须挂在这里才会在有数据时生效。
#[macro_export]
macro_rules! field_state_builders {
    () => {
        /// 展示格式化。store 命中与用 default 两条路径都会经过它。
        pub fn format_state_using(
            mut self,
            format: impl $crate::sdui::IntoClosure<String>,
        ) -> Self {
            self.field.format_state = Some(format.into_closure());
            self
        }
        /// 取值水合之后的钩子。返回值成为本次渲染的字段 state，闭包与规则随后都读它。
        pub fn after_state_hydrated(
            mut self,
            hook: impl $crate::sdui::IntoClosure<String>,
        ) -> Self {
            self.field.after_state_hydrated = Some(hook.into_closure());
            self
        }
        /// 提交面取值。闭包读 `ctx.state()` 拿到声明式管线之后的文本。
        pub fn dehydrate_state_using(
            mut self,
            state: impl $crate::sdui::IntoClosure<$crate::sdui::schema::dehydrate::Value>,
        ) -> Self {
            self.field.dehydrate.state_using = Some(state.into_closure());
            self
        }
        /// 字段是否进提交面。缺省排除不可见、disabled 与 readonly 的字段，显式声明后不再跟随。
        pub fn saved(mut self, saved: impl $crate::sdui::IntoClosure<bool>) -> Self {
            self.field.dehydrate.saved = Some(saved.into_closure());
            self
        }
        pub fn trim(mut self) -> Self {
            self.field.dehydrate.trim = true;
            self
        }
        pub fn strip_characters(mut self, characters: impl IntoIterator<Item = char>) -> Self {
            self.field.dehydrate.strip_characters.extend(characters);
            self
        }
        pub fn transform(
            mut self,
            transform: $crate::sdui::schema::dehydrate::TextTransform,
        ) -> Self {
            self.field.dehydrate.transform = Some(transform);
            self
        }
    };
}
