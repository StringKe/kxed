//! 联动下拉的旧值清理：`options_with` 依赖的上游字段变化后，store 里不在新选项中的取值按未选处理。

use super::{OptionSource, Select};
use crate::sdui::schema::Closure;

impl Select {
    /// 已选值不在本次算出的选项里时按未选处理：单选当作空，多选去掉不在选项里的项。
    /// 渲染、`required` 等校验与提交面读的都是过滤后的取值，换了上游字段后旧值不会被提交；默认关闭。
    /// `remote` 选项每次只加载一页，无法判定取值是否失效，开启后不过滤。
    pub fn clear_when_not_in_options(mut self) -> Self {
        self.clear_when_not_in_options = true;
        self.sync_option_values();
        self
    }

    pub(super) fn option_source(&self) -> OptionSource {
        OptionSource {
            options: self.options.clone(),
            resolver: self.options_resolver.clone(),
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
        if !self.clear_when_not_in_options || self.field.options_procedure.is_some() {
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
