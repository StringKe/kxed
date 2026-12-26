//! 字段自声明联动 builder 宏：为所有字段生成 `depends_on`、`after_state_updated` 与 `after_state_updated_async`。

/// 生成字段级联动与依赖声明 builder；声明联动回调时自动启用 `.live()`，无需重复书写。
#[macro_export]
macro_rules! field_reactivity_builders {
    () => {
        /// 声明本字段依赖的上游字段名（在 Repeater 行内自动按同行 sibling 解析；前缀 `/` 表示顶层绝对路径）。
        /// 渲染期精准登记被依赖字段，避免全表单清空 `local_choices`；事件期上游变更时自动触发下游选项刷新与失效值清理。
        pub fn depends_on<I, S>(mut self, fields: I) -> Self
        where
            I: IntoIterator<Item = S>,
            S: Into<String>,
        {
            for field in fields {
                let name = field.into();
                if !name.is_empty() && !self.field.reactivity.depends_on.contains(&name) {
                    self.field.reactivity.depends_on.push(name);
                }
            }
            self
        }

        /// 字段值按提交语义真正变化后同步执行的联动回调，支持 Repeater 同行 `get_sibling` / `set_sibling*`。
        pub fn after_state_updated<F, O>(mut self, handler: F) -> Self
        where
            F: Fn(&mut $crate::sdui::FieldUpdateCtx<'_, '_>) -> O + Send + Sync + 'static,
            O: $crate::sdui::IntoFieldHookOutcome,
        {
            if self.field.live.is_none() {
                self.field.live = Some($crate::sdui::LiveBinding::input());
            }
            self.field
                .reactivity
                .on_updated
                .push(::std::sync::Arc::new(move |ctx| {
                    handler(ctx).into_field_hook_outcome()
                }));
            self
        }

        /// 字段值按提交语义真正变化后在事件阶段异步执行的联动回调，返回 `FieldMutations` 由框架按版本校验安全回写。
        pub fn after_state_updated_async<F, Fut, O>(mut self, handler: F) -> Self
        where
            F: Fn($crate::sdui::FieldUpdateInput) -> Fut + Send + Sync + 'static,
            Fut: ::std::future::Future<Output = O> + Send + 'static,
            O: $crate::sdui::IntoFieldMutationsOutcome,
        {
            if self.field.live.is_none() {
                self.field.live = Some($crate::sdui::LiveBinding::input());
            }
            self.field
                .reactivity
                .on_updated_async
                .push(::std::sync::Arc::new(move |input| {
                    let fut = handler(input);
                    Box::pin(async move { fut.await.into_field_mutations_outcome() })
                }));
            self
        }
    };
}
