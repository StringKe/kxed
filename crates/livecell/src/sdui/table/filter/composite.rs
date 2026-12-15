//! 复合前置条件格：单格左侧切换筛选维度（如「昵称 / 手机号 / ID」），右侧即时渲染对应控件并自动清理兄弟维度草稿。

use super::{filter_advanced_style, FilterTier, PreparedFilter, TableFilter};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{push_style, RenderSink};

pub struct CompositeFilter {
    id: String,
    label: Option<Closure<String>>,
    options: Vec<Box<dyn TableFilter>>,
    tier: FilterTier,
}

impl CompositeFilter {
    pub fn make(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: None,
            options: Vec::new(),
            tier: FilterTier::Basic,
        }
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

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        if let Some(label) = &self.label {
            return label.get(ctx);
        }
        self.options
            .first()
            .map_or_else(|| self.id.clone(), |opt| opt.label(ctx))
    }

    fn tier(&self) -> FilterTier {
        self.tier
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
        let sub_prepared = filter.sub_prepared(active_opt.keys());
        let sub_control = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            active_opt.control(&sub_prepared, s);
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
