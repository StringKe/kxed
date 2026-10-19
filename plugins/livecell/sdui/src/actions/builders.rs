//! action builder 宏：自定义 action、按钮与链接用它们生成与内置类型完全一致的链式 API。
//! `action_chrome_builders!` 是所有 action 共用的展示与授权面，`action_control_builders!`
//! 追加按钮特有的尺寸、variant 与快捷键，`action_builders!` 再追加确认弹窗。

/// 为持有 `chrome: ActionChrome` 的类型生成通用 builder：文字、可见性、授权、图标、
/// tooltip、badge、颜色、额外 class 与属性、Alpine 指令与资源。
#[macro_export]
macro_rules! action_chrome_builders {
    ($type:ty) => {
        impl $type {
            pub fn label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.chrome.label = label.into_closure();
                self
            }
            /// 只保留可访问名而不渲染文字，图标按钮用它。
            pub fn hidden_label(mut self) -> Self {
                self.chrome.hidden_label = $crate::Closure::value(true);
                self
            }
            pub fn hidden_label_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {
                self.chrome.hidden_label = hidden.into_closure();
                self
            }
            pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {
                self.chrome.visible = visible.into_closure();
                self
            }
            pub fn hidden(self) -> Self {
                self.hidden_if(true)
            }
            pub fn hidden_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {
                let hidden = hidden.into_closure();
                self.chrome.visible = $crate::Closure::new(move |ctx| !hidden.get(ctx));
                self
            }
            /// 授权判定，闭包从 `ClosureCtx::viewer()` 读身份。不成立时整个 action 不渲染。
            pub fn authorize(mut self, authorize: impl $crate::IntoClosure<bool>) -> Self {
                self.chrome.authorize = authorize.into_closure();
                self
            }
            pub fn authorize_viewer(
                mut self,
                authorize: impl Fn(Option<&$crate::Viewer>) -> bool + Send + Sync + 'static,
            ) -> Self {
                self.chrome.authorize = $crate::actions::chrome::viewer_authorizer(authorize);
                self
            }
            pub fn icon(mut self, icon: impl $crate::IntoClosure<$crate::Html>) -> Self {
                self.chrome.icon = Some(icon.into_closure());
                self
            }
            pub fn icon_position(mut self, position: $crate::actions::IconPosition) -> Self {
                self.chrome.icon_position = position;
                self
            }
            pub fn icon_after(self) -> Self {
                self.icon_position($crate::actions::IconPosition::After)
            }
            pub fn tooltip(mut self, tooltip: impl $crate::IntoClosure<String>) -> Self {
                self.chrome.tooltip = Some(tooltip.into_closure());
                self
            }
            pub fn badge(mut self, badge: impl $crate::IntoClosure<String>) -> Self {
                self.chrome.badge = Some(badge.into_closure());
                self
            }
            pub fn badge_color(mut self, color: impl $crate::IntoClosure<$crate::Color>) -> Self {
                self.chrome.badge_color = Some(color.into_closure());
                self
            }
            pub fn color(mut self, color: impl $crate::IntoClosure<$crate::Color>) -> Self {
                self.chrome.color = color.into_closure();
                self
            }
            /// 缺省颜色是中性的 `Color::Default`，主按钮要显式声明；一个按钮区最多一个。
            pub fn primary(self) -> Self {
                self.color($crate::Color::Primary)
            }
            pub fn class(mut self, classes: impl $crate::IntoClosure<String>) -> Self {
                self.chrome.extra_classes.push(classes.into_closure());
                self
            }
            pub fn extra_attribute(
                mut self,
                name: impl $crate::IntoClosure<String>,
                value: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.chrome
                    .extra_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            pub fn alpine(
                mut self,
                directive: impl $crate::IntoClosure<String>,
                expression: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.chrome
                    .alpine
                    .push((directive.into_closure(), expression.into_closure()));
                self
            }
            pub fn style(mut self, style: $crate::Style) -> Self {
                self.chrome.assets = std::mem::take(&mut self.chrome.assets).styles([style]);
                self
            }
            pub fn script(mut self, script: $crate::Script) -> Self {
                self.chrome.assets = std::mem::take(&mut self.chrome.assets).scripts([script]);
                self
            }
        }
    };
}

/// 追加按钮形态特有的 builder：尺寸、variant、禁用与键盘快捷键。
#[macro_export]
macro_rules! action_control_builders {
    ($type:ty) => {
        impl $type {
            pub fn size(mut self, size: impl $crate::IntoClosure<$crate::Size>) -> Self {
                self.chrome.size = size.into_closure();
                self
            }
            pub fn variant(mut self, variant: impl $crate::IntoClosure<$crate::Variant>) -> Self {
                self.chrome.variant = variant.into_closure();
                self
            }
            pub fn outlined(self) -> Self {
                self.variant($crate::Variant::Outlined)
            }
            pub fn ghost(self) -> Self {
                self.variant($crate::Variant::Ghost)
            }
            pub fn light(self) -> Self {
                self.variant($crate::Variant::Light)
            }
            pub fn disabled(mut self) -> Self {
                self.chrome.disabled = $crate::Closure::value(true);
                self
            }
            pub fn disabled_if(mut self, disabled: impl $crate::IntoClosure<bool>) -> Self {
                self.chrome.disabled = disabled.into_closure();
                self
            }
        }
    };
}

/// 追加快捷键 builder。只有自带 Alpine 作用域外壳的类型能用，表达式要靠 `$refs`
/// 才能回到触发按钮，裸控件上没有可解析的作用域。
#[macro_export]
macro_rules! action_keybinding_builders {
    ($type:ty) => {
        impl $type {
            /// 形如 `mod+s`、`shift+d` 的快捷键。`mod` 同时接受 Command 与 Control。
            pub fn keybinding(mut self, binding: impl Into<String>) -> Self {
                self.chrome.keybindings.push(binding.into());
                self
            }
            pub fn keybindings<B>(mut self, bindings: impl IntoIterator<Item = B>) -> Self
            where
                B: Into<String>,
            {
                self.chrome
                    .keybindings
                    .extend(bindings.into_iter().map(Into::into));
                self
            }
        }
    };
}

/// 追加确认弹窗 builder，要求类型同时有 `chrome: ActionChrome` 与 `modal: Option<Modal>`。
#[macro_export]
macro_rules! action_modal_builders {
    ($type:ty) => {
        impl $type {
            pub fn modal(mut self, modal: $crate::actions::Modal) -> Self {
                self.modal = Some(modal);
                self
            }
            /// 点击后先弹确认框。已经配过 modal 时保留原有配置。
            pub fn requires_confirmation(mut self) -> Self {
                if self.modal.is_none() {
                    self.modal = Some(<$crate::actions::Modal as Default>::default());
                }
                self
            }
            pub fn modal_heading(mut self, heading: impl $crate::IntoClosure<String>) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().heading(heading));
                self
            }
            pub fn modal_description(
                mut self,
                description: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.modal = Some(
                    self.modal
                        .take()
                        .unwrap_or_default()
                        .description(description),
                );
                self
            }
            pub fn modal_submit_label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().submit_label(label));
                self
            }
            pub fn modal_cancel_label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().cancel_label(label));
                self
            }
            pub fn modal_icon(mut self, icon: impl $crate::IntoClosure<$crate::Html>) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().icon(icon));
                self
            }
            pub fn modal_color(mut self, color: impl $crate::IntoClosure<$crate::Color>) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().color(color));
                self
            }
            pub fn modal_schema(mut self, schema: impl $crate::IntoSchema) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().schema(schema));
                self
            }
        }
    };
}

/// 一次生成 action 的全套 builder：通用 chrome、按钮控制面、快捷键与确认弹窗。
#[macro_export]
macro_rules! action_builders {
    ($type:ty) => {
        $crate::action_chrome_builders!($type);
        $crate::action_control_builders!($type);
        $crate::action_keybinding_builders!($type);
        $crate::action_modal_builders!($type);
    };
}

pub use crate::{
    action_builders, action_chrome_builders, action_control_builders, action_keybinding_builders,
    action_modal_builders,
};
