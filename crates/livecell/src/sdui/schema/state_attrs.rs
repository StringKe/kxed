//! 连接态属性：把 browser runtime 已实现的 `data-livecell-loading`、`data-livecell-dirty`、`data-livecell-offline`、`data-livecell-target` 与 `data-livecell-class` 行为暴露成服务端可声明的 builder，字段、动作与列共用同一份属性名与取值格式。

use crate::sdui::{write_el, AttrBag, AttrBagExt, RenderSink, RenderSsr};

/// 载体属性名。取值格式必须与 `engine/browser/dom/ui-state.ts` 完全一致，任何一侧改名都会让声明与行为静默脱节。
pub const LOADING_ATTRIBUTE: &str = "data-livecell-loading";
pub const DIRTY_ATTRIBUTE: &str = "data-livecell-dirty";
pub const OFFLINE_ATTRIBUTE: &str = "data-livecell-offline";
pub const TARGET_ATTRIBUTE: &str = "data-livecell-target";
pub const CLASS_ATTRIBUTE: &str = "data-livecell-class";

/// 元素显示与否所跟随的连接态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateTrigger {
    /// 有匹配 target 的命令在途。
    Loading,
    /// 有匹配 target 的字段被改过且尚未被服务端确认。
    Dirty,
    /// 已建立的连接断开、重连握手完成之前；首屏握手之前不算。runtime 不为该态读取 target。
    Offline,
}

impl StateTrigger {
    pub const fn attribute(self) -> &'static str {
        match self {
            Self::Loading => LOADING_ATTRIBUTE,
            Self::Dirty => DIRTY_ATTRIBUTE,
            Self::Offline => OFFLINE_ATTRIBUTE,
        }
    }

    /// runtime 只在 loading 与 dirty 两态按 target 过滤，offline 是全局态。
    pub const fn reads_targets(self) -> bool {
        !matches!(self, Self::Offline)
    }
}

/// 一组连接态属性。挂上它的元素由 runtime 每帧接管 `hidden` 与 `aria-hidden`：状态成立时显示，不成立时隐藏，因此它描述的是指示器元素，不是被指示的控件本身。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateAttrs {
    trigger: StateTrigger,
    targets: Vec<String>,
    classes: Vec<String>,
}

impl StateAttrs {
    /// 命令在途时显示。
    pub fn loading() -> Self {
        Self::new(StateTrigger::Loading)
    }

    /// 字段有未确认改动时显示。
    pub fn dirty() -> Self {
        Self::new(StateTrigger::Dirty)
    }

    /// 连接断开时显示。
    pub fn offline() -> Self {
        Self::new(StateTrigger::Offline)
    }

    fn new(trigger: StateTrigger) -> Self {
        Self {
            trigger,
            targets: Vec::new(),
            classes: Vec::new(),
        }
    }

    /// 追加一个关注目标：loading 用动作方法名，dirty 用字段名。一个 target 都不声明表示关注全部在途命令或全部脏字段。
    pub fn target(mut self, target: impl Into<String>) -> Self {
        let target = target.into();
        if !target.trim().is_empty() {
            self.targets.push(target.trim().to_string());
        }
        self
    }

    pub fn targets(mut self, targets: impl IntoIterator<Item = impl Into<String>>) -> Self {
        for target in targets {
            self = self.target(target);
        }
        self
    }

    /// 追加状态成立时切换的 class token，空格分隔的多个 token 一次写入。
    pub fn toggle_class(mut self, classes: impl Into<String>) -> Self {
        let classes = classes.into();
        for token in classes.split_whitespace() {
            self.classes.push(token.to_string());
        }
        self
    }

    pub fn trigger(&self) -> StateTrigger {
        self.trigger
    }

    /// 展开成属性名与取值。target 为空或该状态不读 target 时整条省略，避免渲染出 runtime 永远不会读的属性。
    pub fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut pairs = vec![(self.trigger.attribute(), String::new())];
        if self.trigger.reads_targets() && !self.targets.is_empty() {
            pairs.push((TARGET_ATTRIBUTE, self.targets.join(",")));
        }
        if !self.classes.is_empty() {
            pairs.push((CLASS_ATTRIBUTE, self.classes.join(" ")));
        }
        pairs
    }

    /// 写进任意属性集合，供字段外壳、动作按钮与表格单元共用同一条写入路径。
    pub fn apply(&self, attributes: AttrBag) -> AttrBag {
        self.pairs()
            .into_iter()
            .fold(attributes, |attributes, (name, value)| {
                attributes.attr(name, value)
            })
    }

    /// 渲染一个独立的状态指示器。首帧前先按隐藏渲染，让 runtime 的第一次 UI frame 决定可见性，避免加载指示器在挂载瞬间闪一下。
    pub fn indicator(&self, content: impl RenderSsr, sink: &mut RenderSink<'_>) {
        let attrs = self
            .apply(AttrBag::new())
            .boolean("hidden", true)
            .aria("hidden", "true");
        write_el(sink, "span", &attrs, |s| content.render_to(s));
    }
}

/// 属性集合上的链式入口，让组件在既有 builder 链里直接接上连接态。
pub trait StateAttributes: Sized {
    fn state(self, state: &StateAttrs) -> Self;
}

impl StateAttributes for AttrBag {
    fn state(self, state: &StateAttrs) -> Self {
        state.apply(self)
    }
}

/// 为持有 `field: Field` 的类型生成 `ui_state` builder：整块字段跟随连接态显示或隐藏。属性写在字段 wrapper 上，因此它管的是整个字段外壳，不是内部控件。名字与取值水合的 `field_state_builders!` 区分开：这里的 state 指连接态，不是字段取值。
#[macro_export]
macro_rules! field_ui_state_builders {
    () => {
        pub fn ui_state(mut self, state: $crate::sdui::StateAttrs) -> Self {
            for (name, value) in state.pairs() {
                self.field.extra_attributes.push((
                    $crate::sdui::Closure::value(name.to_string()),
                    $crate::sdui::Closure::value(value),
                ));
            }
            self
        }
    };
}

pub use crate::sdui::field_ui_state_builders;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_indicator_carries_the_runtime_attribute_names_and_formats() {
        let markup = crate::sdui::render_to_string(|sink| {
            StateAttrs::loading()
                .target("save")
                .target("publish")
                .toggle_class("is-busy has-spinner")
                .indicator("Saving", sink);
        });
        assert!(markup.contains(" data-livecell-loading=\"\""));
        assert!(markup.contains(" data-livecell-target=\"save,publish\""));
        assert!(markup.contains(" data-livecell-class=\"is-busy has-spinner\""));
        assert!(markup.contains(" hidden"));
        assert!(markup.contains(" aria-hidden=\"true\""));
        assert!(markup.contains("Saving"));
    }

    #[test]
    fn dirty_state_without_targets_omits_the_target_attribute() {
        let attributes = StateAttrs::dirty().apply(AttrBag::new());
        let markup = crate::sdui::render_to_string(|sink| {
            crate::view! { <span ..attributes></span> }.render_to(sink);
        });
        assert!(markup.contains(" data-livecell-dirty=\"\""));
        assert!(!markup.contains("data-livecell-target"));
    }

    #[test]
    fn offline_state_drops_targets_because_the_runtime_never_reads_them() {
        let state = StateAttrs::offline().target("save");
        assert_eq!(state.pairs(), vec![(OFFLINE_ATTRIBUTE, String::new())]);
        assert!(!StateTrigger::Offline.reads_targets());
    }

    #[test]
    fn target_and_class_tokens_are_trimmed_and_split_on_whitespace() {
        let state = StateAttrs::loading()
            .targets(["  save  ", "", "   "])
            .toggle_class("  one   two  ");
        assert_eq!(
            state.pairs(),
            vec![
                (LOADING_ATTRIBUTE, String::new()),
                (TARGET_ATTRIBUTE, "save".to_string()),
                (CLASS_ATTRIBUTE, "one two".to_string()),
            ],
        );
    }
}
