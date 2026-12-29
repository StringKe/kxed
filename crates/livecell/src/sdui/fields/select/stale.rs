//! 联动下拉的旧值清理与选项来源合并：`options_with` 依赖的上游字段变化后，不在新选项中的取值按未选处理。

#[cfg(feature = "fly")]
use super::async_options;
use super::{CLEAR_ACTION_SENTINEL, Select, SelectOption};
use crate::sdui::schema::{Closure, ClosureCtx};

/// 静态选项、`options_with` 与 `options_async` 三路来源合并后的选项，同值后出现的覆盖先出现的并保留位置。
/// 渲染与 `clear_when_not_in_options` 的取值过滤共用它，过滤闭包持有一份克隆，因此不依赖 builder 调用顺序。
#[derive(Clone)]
pub(super) struct OptionSource {
    pub(super) options: Vec<SelectOption>,
    pub(super) resolver: Closure<Vec<SelectOption>>,
    pub(super) clear_action_option: Option<Closure<String>>,
    #[cfg(feature = "fly")]
    pub(super) has_async: bool,
}

impl OptionSource {
    pub(super) fn collect(&self, name: &str, ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
        let mut options: Vec<SelectOption> = Vec::with_capacity(
            self.options.len() + usize::from(self.clear_action_option.is_some()),
        );
        let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut push_unique = |option: SelectOption| {
            let value = option.value.get(ctx);
            if let Some(&idx) = seen.get(&value) {
                options[idx] = option;
            } else {
                seen.insert(value, options.len());
                options.push(option);
            }
        };
        if let Some(label) = &self.clear_action_option {
            push_unique(SelectOption::new(CLEAR_ACTION_SENTINEL, label.clone()));
        }
        for option in self.options.iter().cloned() {
            push_unique(option);
        }
        for option in self.resolver.get(ctx) {
            push_unique(option);
        }
        #[cfg(feature = "fly")]
        if self.has_async {
            for option in async_options::loaded(name, ctx) {
                push_unique(option);
            }
        }
        #[cfg(not(feature = "fly"))]
        let _ = name;
        options
    }
}

impl Select {
    /// 已选值不在本次算出的选项里时按未选处理：单选当作空，多选去掉不在选项里的项。
    /// 渲染、`required` 等校验与提交面读的都是过滤后的取值，换了上游字段后旧值不会被提交；默认关闭。
    /// `remote` 选项每次只加载一页，无法判定取值是否失效，开启后不过滤。
    pub fn clear_when_not_in_options(mut self) -> Self {
        self.clear_when_not_in_options = true;
        self.field.clear_when_not_in_options = true;
        self.sync_option_values();
        self
    }

    pub(super) fn option_source(&self) -> OptionSource {
        OptionSource {
            options: self.options.clone(),
            resolver: self.options_resolver.clone(),
            clear_action_option: self.clear_action_option.clone(),
            #[cfg(feature = "fly")]
            has_async: self.field.async_options.is_some(),
        }
    }

    /// 选项来源变化的 builder 都调用它，保证 Field 上的过滤闭包与选项文字看到最终声明的选项。
    pub(super) fn sync_option_values(&mut self) {
        let labels = self.option_source();
        self.field.option_labels = Some(Closure::new(move |ctx| {
            labels
                .collect(ctx.name(), ctx)
                .iter()
                .map(|option| (option.value.get(ctx), option.label.get(ctx)))
                .collect()
        }));
        if !self.clear_when_not_in_options
            || self.field.options_procedure.is_some()
            || self.field.remote_options_loader.is_some()
        {
            self.field.option_values = None;
            return;
        }
        let source = self.option_source();
        self.field.option_values = Some(Closure::new(move |ctx| {
            source
                .collect(ctx.name(), ctx)
                .iter()
                .map(|option| option.value.get(ctx))
                .collect()
        }));
    }
}
