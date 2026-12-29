//! 字段自声明联动 builder 宏：为所有字段生成 `depends_on`、`after_state_updated` 与 `after_state_updated_async`。

/// 允许 `.depends_on("parent")` 单字段写法与 `.depends_on(["a", "b"])` 多字段写法共存。
pub trait IntoFieldDeps {
    fn into_field_deps(self) -> Vec<String>;
}

impl IntoFieldDeps for &str {
    fn into_field_deps(self) -> Vec<String> {
        vec![self.to_owned()]
    }
}

impl IntoFieldDeps for String {
    fn into_field_deps(self) -> Vec<String> {
        vec![self]
    }
}

impl IntoFieldDeps for &String {
    fn into_field_deps(self) -> Vec<String> {
        vec![self.clone()]
    }
}

impl<S: Into<String>, const N: usize> IntoFieldDeps for [S; N] {
    fn into_field_deps(self) -> Vec<String> {
        self.into_iter().map(Into::into).collect()
    }
}

impl<S: AsRef<str>> IntoFieldDeps for &[S] {
    fn into_field_deps(self) -> Vec<String> {
        self.iter().map(|s| s.as_ref().to_owned()).collect()
    }
}

impl<S: Into<String>> IntoFieldDeps for Vec<S> {
    fn into_field_deps(self) -> Vec<String> {
        self.into_iter().map(Into::into).collect()
    }
}

/// 生成字段级联动与依赖声明 builder；声明联动回调时自动启用 `.live()`，无需重复书写。
#[macro_export]
macro_rules! field_reactivity_builders {
    () => {
        /// 声明本字段依赖的上游字段名（支持单字段 `"parent"` 或多字段 `["a", "b"]`；在 Repeater 行内自动按同行 sibling 解析；前缀 `/` 表示顶层绝对路径）。
        /// 渲染期精准登记被依赖字段，避免全表单清空 `local_choices`；事件期上游变更时自动触发下游选项刷新与失效值清理。
        pub fn depends_on(
            mut self,
            fields: impl $crate::sdui::schema::field_api::IntoFieldDeps,
        ) -> Self {
            for name in fields.into_field_deps() {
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
