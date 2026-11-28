//! 校验声明 builder：规则、字段称呼与按规则 key 覆盖的文案。

/// 生成 `rule`、`rules`、`validation_attribute`、`validation_message` 与 `mark_as_required` builder。规则一处声明同时驱动 HTML 约束与服务端判定。
#[macro_export]
macro_rules! field_validation_builders {
    () => {
        pub fn rule(mut self, rule: $crate::sdui::schema::validation::Rule) -> Self {
            self.field.rules.push(rule);
            self
        }
        pub fn rules(
            mut self,
            rules: impl IntoIterator<Item = $crate::sdui::schema::validation::Rule>,
        ) -> Self {
            self.field.rules.extend(rules);
            self
        }
        /// 错误信息里字段的称呼。缺省用 label，label 也没有时用字段名。
        pub fn validation_attribute(
            mut self,
            attribute: impl $crate::sdui::IntoClosure<String>,
        ) -> Self {
            self.field.validation_attribute = Some(attribute.into_closure());
            self
        }
        /// 按规则 key 覆盖失败文案，`:attribute` 会被替换成字段称呼。
        pub fn validation_message(
            mut self,
            rule: &'static str,
            message: impl $crate::sdui::IntoClosure<String>,
        ) -> Self {
            self.field
                .validation_messages
                .insert(rule, message.into_closure());
            self
        }
        /// 只控制 label 星号，不改 required 属性与服务端判定。
        pub fn mark_as_required(mut self) -> Self {
            self.field.mark_as_required = Some($crate::sdui::Closure::value(true));
            self
        }
        pub fn mark_as_required_if(mut self, marked: impl $crate::sdui::IntoClosure<bool>) -> Self {
            self.field.mark_as_required = Some(marked.into_closure());
            self
        }
    };
}
