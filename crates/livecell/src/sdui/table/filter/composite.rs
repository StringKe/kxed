//! 复合前置条件格：切换筛选维度（如「会员账号 / 会员ID / 手机号」），即时渲染对应控件并自动清理兄弟维度草稿。
//! 支持下拉模式（默认，适合单行筛选栏）与单选行模式（`.radio()`，适合业务高级搜索弹窗搭配批量多行文本框）。

use super::{FilterTier, PreparedFilter, TableFilter, filter_advanced_style};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CompositeSelector {
    #[default]
    Select,
    Radio,
}

pub struct CompositeFilter {
    id: String,
    label: Option<Closure<String>>,
    options: Vec<Box<dyn TableFilter>>,
    selector: CompositeSelector,
    tier: FilterTier,
}

impl CompositeFilter {
    pub fn make(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: None,
            options: Vec::new(),
            selector: CompositeSelector::Select,
            tier: FilterTier::Basic,
        }
    }

    /// 切换为单选按钮行布局：上方一行 `Radio` 选择查询维度，下方全宽渲染选中维度的控件。
    pub fn radio(mut self) -> Self {
        self.selector = CompositeSelector::Radio;
        self
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn option(mut self, filter: impl TableFilter) -> Self {
        self.options.push(Box::new(filter));
        self
    }

    pub fn options<F: TableFilter>(mut self, filters: impl IntoIterator<Item = F>) -> Self {
        self.options.extend(
            filters
                .into_iter()
                .map(|filter| Box::new(filter) as Box<dyn TableFilter>),
        );
        self
    }

    pub fn tier(mut self, tier: FilterTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn advanced(self) -> Self {
        self.tier(FilterTier::Advanced)
    }

    fn active_index(&self, filter: &PreparedFilter<'_>) -> usize {
        if let Some(idx) = filter
            .composite_dim(&self.id)
            .filter(|&idx| idx < self.options.len())
        {
            return idx;
        }
        self.options
            .iter()
            .position(|opt| opt.keys().iter().any(|key| filter.value(key).is_some()))
            .unwrap_or(0)
    }
}

impl TableFilter for CompositeFilter {
    fn keys(&self) -> Vec<String> {
        self.options.iter().flat_map(|opt| opt.keys()).collect()
    }

    fn off_url_keys(&self) -> Vec<String> {
        self.options
            .iter()
            .flat_map(|opt| opt.off_url_keys())
            .collect()
    }

    fn multi_keys(&self) -> Vec<String> {
        self.options
            .iter()
            .flat_map(|opt| opt.multi_keys())
            .collect()
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        if let Some(label) = &self.label {
            return label.get(ctx);
        }
        self.options
            .first()
            .map_or_else(|| self.id.clone(), |opt| opt.label(ctx))
    }

    fn label_for_key(&self, key: &str, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.options
            .iter()
            .find_map(|opt| opt.label_for_key(key, ctx))
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn has_draft(&self) -> bool {
        self.options.iter().all(|opt| opt.has_draft())
    }

    fn is_outer_label_hidden(&self) -> bool {
        true
    }

    fn composite_group(&self) -> Option<(String, Vec<Vec<String>>)> {
        Some((
            self.id.clone(),
            self.options.iter().map(|opt| opt.keys()).collect(),
        ))
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        if self.options.is_empty() {
            return;
        }
        push_style(sink, filter_advanced_style());
        let ctx = filter.ctx();
        let active_idx = self.active_index(filter);
        let active_opt = &self.options[active_idx];
        let dim_label = self.label(ctx);
        let dim_options: Vec<(String, String)> = self
            .options
            .iter()
            .enumerate()
            .map(|(idx, opt)| (idx.to_string(), opt.label(ctx)))
            .collect();
        let sub_prepared = filter.sub_prepared(active_opt.keys());
        let sub_control = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            active_opt.control(&sub_prepared, s);
        });
        if self.selector == CompositeSelector::Radio {
            // 窄屏抽屉里还有同一路径的草稿版：同名的两组 radio 在浏览器里只能选中一个。
            let group_name = format!(
                "kxed-composite-{}{}",
                filter
                    .composite_dim_target(&self.id)
                    .replace([':', '$', '.'], "-"),
                if filter.is_drafting() { "-draft" } else { "" }
            );
            let model = filter.composite_dim_target(&self.id);
            let radios = crate::Lazy::new(|s: &mut RenderSink<'_>| {
                for (idx, (value, label)) in dim_options.iter().enumerate() {
                    let mut input = AttrBag::new()
                        .attr("type", "radio")
                        .attr("name", &group_name)
                        .attr("value", value)
                        .data("livecell-model", &model)
                        .data("livecell-events", "change");
                    if idx == active_idx {
                        input = input.bool_attr("checked", true);
                    }
                    s.render(crate::view! {
                        <label class="kxed-filter-composite-radio-option">
                            <input ..&input>
                            <span>{label}</span>
                        </label>
                    });
                }
            });
            sink.render(crate::view! {
                <div class="kxed-filter-composite-radio">
                    <div class="kxed-filter-composite-radio-group" role="radiogroup" aria-label={&dim_label} data-livecell-field="">
                        {&radios}
                    </div>
                    <div class="kxed-filter-composite-radio-control">{&sub_control}</div>
                </div>
            });
            return;
        }
        let dim_select = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            SimpleSelect::new(&dim_label, active_idx.to_string())
                .model(filter.composite_dim_target(&self.id))
                .compact()
                .options(
                    dim_options
                        .iter()
                        .map(|(value, label)| SimpleOption::new(value, label)),
                )
                .render(s);
        });
        sink.render(crate::view! {
            <div class="kxed-filter-composite">
                <div class="kxed-filter-composite-dim">{&dim_select}</div>
                <div class="kxed-filter-composite-control">{&sub_control}</div>
            </div>
        });
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let parts: Vec<String> = self
            .options
            .iter()
            .filter_map(|opt| opt.indicator(&filter.sub_prepared(opt.keys())))
            .collect();
        (!parts.is_empty()).then(|| parts.join("; "))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let parts: Vec<String> = self
            .options
            .iter()
            .filter_map(|opt| {
                let sub = filter.sub_prepared(opt.keys());
                let summary = opt.summary(&sub)?;
                Some(format!("{}: {summary}", opt.label(filter.ctx())))
            })
            .collect();
        (!parts.is_empty()).then(|| parts.join("; "))
    }

    fn active_chips(&self, filter: &PreparedFilter<'_>) -> Vec<(String, String, String)> {
        self.options
            .iter()
            .flat_map(|opt| opt.active_chips(&filter.sub_prepared(opt.keys())))
            .collect()
    }

    #[cfg(feature = "fly")]
    fn async_options_loaders(&self) -> Vec<(String, super::select::AsyncFilterOptionsLoader)> {
        self.options
            .iter()
            .flat_map(|opt| opt.async_options_loaders())
            .collect()
    }
}
