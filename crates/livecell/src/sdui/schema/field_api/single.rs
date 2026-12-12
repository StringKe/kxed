//! 单点 builder 宏：不用整套 `field_builders!` 的字段按需逐个调用。

/// 为持有 `field: Field` 的类型生成 `class` builder，追加控件的额外 class。`field_builders!` 已经包含它，只有自建 builder 集合的字段才单独调用。
#[macro_export]
macro_rules! field_class_builders {
    () => {
        pub fn class(mut self, classes: impl $crate::sdui::IntoClosure<String>) -> Self {
            self.field.extra_classes.push(classes.into_closure());
            self
        }
    };
}

/// 生成 `extra_input_attribute` builder，把任意属性写到控件元素而不是 wrapper 上。
#[macro_export]
macro_rules! field_input_attribute_builders {
    () => {
        pub fn extra_input_attribute(
            mut self,
            name: impl $crate::sdui::IntoClosure<String>,
            value: impl $crate::sdui::IntoClosure<String>,
        ) -> Self {
            self.field
                .extra_input_attributes
                .push((name.into_closure(), value.into_closure()));
            self
        }
    };
}

/// 生成 `live`、`live_with` 与 `debounce` builder，声明字段值变化时回传服务端的时机。
#[macro_export]
macro_rules! field_live_builders {
    () => {
        pub fn on(
            mut self,
            event: $crate::sdui::DomEvent,
            action: $crate::sdui::EventAction,
        ) -> Self {
            self.field.attributes = self.field.attributes.on(event, action);
            self
        }
        pub fn live(mut self) -> Self {
            self.field.live = Some($crate::sdui::LiveBinding::input());
            self
        }
        pub fn live_via(mut self, transport: $crate::sdui::CommandTransport) -> Self {
            let binding = self
                .field
                .live
                .take()
                .unwrap_or_else($crate::sdui::LiveBinding::input);
            self.field.live = Some(binding.via(transport));
            self
        }
        pub fn live_with(mut self, binding: $crate::sdui::LiveBinding) -> Self {
            self.field.debounce = $crate::sdui::Closure::value(::std::time::Duration::from_millis(
                binding.debounce_ms(),
            ));
            self.field.live = Some(binding);
            self
        }
        pub fn debounce(
            mut self,
            delay: impl $crate::sdui::IntoClosure<::std::time::Duration>,
        ) -> Self {
            if let Some(binding) = self.field.live.take() {
                self.field.live = Some(binding.debounce(::std::time::Duration::ZERO));
            }
            self.field.debounce = delay.into_closure();
            self
        }
    };
}

/// 生成 `visible`、`hidden` 与 `hidden_if` builder，让字段按运行期条件整体隐藏。
#[macro_export]
macro_rules! field_visibility_builders {
    () => {
        pub fn visible(mut self, visible: impl $crate::sdui::IntoClosure<bool>) -> Self {
            self.field.visible = visible.into_closure();
            self
        }
        /// `visible` 的反向糖，条件成立时字段整体不渲染。
        pub fn hidden(self) -> Self {
            self.hidden_if(true)
        }
        pub fn hidden_if(mut self, hidden: impl $crate::sdui::IntoClosure<bool>) -> Self {
            let hidden = hidden.into_closure();
            self.field.visible = $crate::sdui::Closure::new(move |ctx| !hidden.get(ctx));
            self
        }
        /// 本地联动：条件成立时字段可见。字段总是渲染，浏览器在条件涉及的字段变化时当帧切换显隐，不往返；服务端按同一条件求值，不可见时不校验，也不进提交面。与 `visible`、`hidden_if` 同时声明时两者都要成立。
        pub fn visible_when(mut self, condition: $crate::sdui::Condition) -> Self {
            self.field.visible_when = Some(condition);
            self
        }
        /// `visible_when` 的反向糖。
        pub fn hidden_when(self, condition: $crate::sdui::Condition) -> Self {
            self.visible_when(condition.not())
        }
    };
}

/// 生成 `alpine` builder，向控件写入 Alpine 指令与表达式。
#[macro_export]
macro_rules! field_alpine_builders {
    () => {
        pub fn alpine(
            mut self,
            directive: impl $crate::sdui::IntoClosure<String>,
            expression: impl $crate::sdui::IntoClosure<String>,
        ) -> Self {
            self.field
                .alpine
                .push((directive.into_closure(), expression.into_closure()));
            self
        }
    };
}

/// 生成字段级 `style` 与 `script` builder，资源随字段 HTML 一起收集。
#[macro_export]
macro_rules! field_asset_builders {
    () => {
        pub fn style(mut self, style: $crate::sdui::Style) -> Self {
            self.field.assets = std::mem::take(&mut self.field.assets).styles([style]);
            self
        }
        pub fn script(mut self, script: $crate::sdui::Script) -> Self {
            self.field.assets = std::mem::take(&mut self.field.assets).scripts([script]);
            self
        }
    };
}

/// 生成 `style` 与 `script` builder，供不持有 `Field` 的布局与动作组件复用；参数是该类型里 `Assets` 成员的字段名。
#[macro_export]
macro_rules! component_asset_builders {
    ($assets:ident) => {
        pub fn style(mut self, style: $crate::sdui::Style) -> Self {
            self.$assets = std::mem::take(&mut self.$assets).styles([style]);
            self
        }
        pub fn script(mut self, script: $crate::sdui::Script) -> Self {
            self.$assets = std::mem::take(&mut self.$assets).scripts([script]);
            self
        }
    };
}
