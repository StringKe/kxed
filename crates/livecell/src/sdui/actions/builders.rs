//! action builder 宏：自定义 action、按钮与链接用它们生成与内置类型完全一致的链式 API。
//! `action_chrome_builders!` 是所有 action 共用的展示与授权面，`action_hidden_label_builders!` 给触发器加画成 ActionIcon 的开关，`action_control_builders!` 追加按钮特有的尺寸、variant 与快捷键，`action_builders!` 再追加确认弹窗。

/// 为持有 `chrome: ActionChrome` 的类型生成通用 builder：文字、可见性、授权、图标、tooltip、badge、颜色、额外 class 与属性、Alpine 指令与资源。
#[macro_export]
macro_rules! action_chrome_builders {
    ($type:ty) => {
        impl $type {
            pub fn label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.chrome.label = label.into_closure();
                self
            }
            pub fn visible(mut self, visible: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.chrome.visible = visible.into_closure();
                self
            }
            pub fn hidden(self) -> Self {
                self.hidden_if(true)
            }
            pub fn hidden_if(mut self, hidden: impl $crate::sdui::IntoClosure<bool>) -> Self {
                let hidden = hidden.into_closure();
                self.chrome.visible = $crate::sdui::Closure::new(move |ctx| !hidden.get(ctx));
                self
            }
            /// 授权判定，闭包从 `ClosureCtx::viewer()` 读身份。不成立时整个 action 不渲染。
            pub fn authorize(mut self, authorize: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.chrome.authorize = authorize.into_closure();
                self
            }
            pub fn authorize_viewer(
                mut self,
                authorize: impl Fn(Option<&$crate::sdui::Viewer>) -> bool + Send + Sync + 'static,
            ) -> Self {
                self.chrome.authorize = $crate::sdui::actions::chrome::viewer_authorizer(authorize);
                self
            }
            pub fn icon(
                mut self,
                icon: impl $crate::sdui::IntoClosure<$crate::sdui::PreEscaped<String>>,
            ) -> Self {
                self.chrome.icon = Some(icon.into_closure());
                self
            }
            pub fn icon_position(mut self, position: $crate::sdui::actions::IconPosition) -> Self {
                self.chrome.icon_position = position;
                self
            }
            pub fn icon_after(self) -> Self {
                self.icon_position($crate::sdui::actions::IconPosition::After)
            }
            pub fn tooltip(mut self, tooltip: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.chrome.tooltip = Some(tooltip.into_closure());
                self
            }
            pub fn badge(mut self, badge: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.chrome.badge = Some(badge.into_closure());
                self
            }
            pub fn badge_color(
                mut self,
                color: impl $crate::sdui::IntoClosure<$crate::sdui::Color>,
            ) -> Self {
                self.chrome.badge_color = Some(color.into_closure());
                self
            }
            /// 危险动作只认 `Color::Danger`：红色、Fly 页头排到末尾与确认键配色都按它判断，不按动作名推断。按风险定色的规则见 SDUI-LAYOUT.md「操作按钮的颜色与二次确认」。
            pub fn color(
                mut self,
                color: impl $crate::sdui::IntoClosure<$crate::sdui::Color>,
            ) -> Self {
                self.chrome.color = color.into_closure();
                self
            }
            /// `primary`、`danger`、`warning` 只设颜色，不改变体。
            pub fn primary(self) -> Self {
                self.color($crate::sdui::Color::Primary)
            }
            pub fn danger(self) -> Self {
                self.color($crate::sdui::Color::Danger)
            }
            pub fn warning(self) -> Self {
                self.color($crate::sdui::Color::Warning)
            }
            pub fn class(mut self, classes: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.chrome.extra_classes.push(classes.into_closure());
                self
            }
            pub fn extra_attribute(
                mut self,
                name: impl $crate::sdui::IntoClosure<String>,
                value: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.chrome
                    .extra_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            pub fn alpine(
                mut self,
                directive: impl $crate::sdui::IntoClosure<String>,
                expression: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.chrome
                    .alpine
                    .push((directive.into_closure(), expression.into_closure()));
                self
            }
            pub fn style(mut self, style: $crate::sdui::Style) -> Self {
                self.chrome.assets = std::mem::take(&mut self.chrome.assets).styles([style]);
                self
            }
            pub fn script(mut self, script: $crate::sdui::Script) -> Self {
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
            pub fn size(
                mut self,
                size: impl $crate::sdui::IntoClosure<$crate::sdui::Size>,
            ) -> Self {
                let size = size.into_closure();
                self.chrome.size = $crate::sdui::Closure::new(move |ctx| Some(size.get(ctx)));
                self
            }
            pub fn variant(
                mut self,
                variant: impl $crate::sdui::IntoClosure<$crate::sdui::Variant>,
            ) -> Self {
                let variant = variant.into_closure();
                self.chrome.variant = $crate::sdui::Closure::new(move |ctx| Some(variant.get(ctx)));
                self
            }
            /// 中性按钮，对应 Mantine 的 `variant="default"`；方法名避开 `Default::default`。
            pub fn variant_default(self) -> Self {
                self.variant($crate::sdui::Variant::Default)
            }
            pub fn transparent(self) -> Self {
                self.variant($crate::sdui::Variant::Transparent)
            }
            pub fn white(self) -> Self {
                self.variant($crate::sdui::Variant::White)
            }
            pub fn outline(self) -> Self {
                self.variant($crate::sdui::Variant::Outline)
            }
            pub fn subtle(self) -> Self {
                self.variant($crate::sdui::Variant::Subtle)
            }
            pub fn light(self) -> Self {
                self.variant($crate::sdui::Variant::Light)
            }
            pub fn disabled(mut self) -> Self {
                self.chrome.disabled = $crate::sdui::Closure::value(true);
                self
            }
            pub fn disabled_if(mut self, disabled: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.chrome.disabled = disabled.into_closure();
                self
            }
        }
    };
}

/// 追加快捷键 builder。只有自带 Alpine 作用域外壳的类型能用，表达式要靠 `$refs` 才能回到触发按钮，裸控件上没有可解析的作用域。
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
            pub fn modal(mut self, modal: $crate::sdui::actions::Modal) -> Self {
                self.modal = Some(modal);
                self
            }
            /// 点击后先弹确认框，用于高风险、破坏性或需要填内容的操作（选用规则见 SDUI-LAYOUT.md「操作按钮的颜色与二次确认」）。已经配过 modal 时保留原有配置。
            pub fn requires_confirmation(mut self) -> Self {
                if self.modal.is_none() {
                    self.modal = Some(<$crate::sdui::actions::Modal as Default>::default());
                }
                self
            }
            pub fn modal_heading(
                mut self,
                heading: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().heading(heading));
                self
            }
            pub fn modal_description(
                mut self,
                description: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.modal = Some(
                    self.modal
                        .take()
                        .unwrap_or_default()
                        .description(description),
                );
                self
            }
            pub fn modal_submit_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().submit_label(label));
                self
            }
            pub fn modal_cancel_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().cancel_label(label));
                self
            }
            pub fn modal_icon(
                mut self,
                icon: impl $crate::sdui::IntoClosure<$crate::sdui::PreEscaped<String>>,
            ) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().icon(icon));
                self
            }
            pub fn modal_color(
                mut self,
                color: impl $crate::sdui::IntoClosure<$crate::sdui::Color>,
            ) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().color(color));
                self
            }
            pub fn modal_schema(mut self, schema: impl $crate::sdui::IntoSchema) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().schema(schema));
                self
            }
            /// 弹窗切换为侧滑抽屉渲染（复用 `Drawer`）。
            pub fn slide_over(mut self) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().slide_over());
                self
            }
            /// 设置弹窗或侧滑抽屉的尺寸档位（宽/窄尺寸）。
            pub fn modal_size(
                mut self,
                size: impl $crate::sdui::IntoClosure<$crate::sdui::OverlaySize>,
            ) -> Self {
                self.modal = Some(self.modal.take().unwrap_or_default().size(size));
                self
            }
            /// 显式允许点击遮罩关闭弹窗/抽屉。
            pub fn close_on_backdrop_click(self) -> Self {
                self.close_on_backdrop_click_if(true)
            }
            pub fn close_on_backdrop_click_if(
                mut self,
                allow: impl $crate::sdui::IntoClosure<bool>,
            ) -> Self {
                self.modal = Some(
                    self.modal
                        .take()
                        .unwrap_or_default()
                        .close_on_backdrop_click_if(allow),
                );
                self
            }
            /// 显式禁止点击遮罩关闭弹窗/抽屉。
            pub fn without_close_on_backdrop_click(self) -> Self {
                self.close_on_backdrop_click_if(false)
            }
            pub fn without_close_on_backdrop_click_if(
                mut self,
                off: impl $crate::sdui::IntoClosure<bool>,
            ) -> Self {
                self.modal = Some(
                    self.modal
                        .take()
                        .unwrap_or_default()
                        .without_close_on_backdrop_click_if(off),
                );
                self
            }
        }
    };
}

/// 触发器的 `hidden_label`：只保留可访问名、不渲染文字，触发器画成 ActionIcon（相当于 Mantine 把 ActionIcon 放进 Menu.Target）。`Button` 不生成它，单独的图标键用 `ActionIcon::make`。
#[macro_export]
macro_rules! action_hidden_label_builders {
    ($type:ty) => {
        impl $type {
            pub fn hidden_label(mut self) -> Self {
                self.chrome.hidden_label = $crate::sdui::Closure::value(true);
                self
            }
            pub fn hidden_label_if(mut self, hidden: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.chrome.hidden_label = hidden.into_closure();
                self
            }
        }
    };
}

/// 一次生成 action 的全套 builder：通用 chrome、`hidden_label`、按钮控制面、快捷键与确认弹窗。
#[macro_export]
macro_rules! action_builders {
    ($type:ty) => {
        $crate::sdui::action_chrome_builders!($type);
        $crate::sdui::action_hidden_label_builders!($type);
        $crate::sdui::action_control_builders!($type);
        $crate::sdui::action_keybinding_builders!($type);
        $crate::sdui::action_modal_builders!($type);
    };
}

pub use crate::sdui::{
    action_builders, action_chrome_builders, action_control_builders, action_hidden_label_builders,
    action_keybinding_builders, action_modal_builders,
};
