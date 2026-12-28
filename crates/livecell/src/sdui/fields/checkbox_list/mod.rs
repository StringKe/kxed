mod render;

use super::choice::{GridDirection, OptionGrid, choice_style, define_choice_option};
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, field::Field, field_api::field_builders,
};

define_choice_option!(CheckboxOption);

/// `CheckboxList` 内的分组定义（如按应用分组的权限集合）。
#[derive(Clone)]
pub struct CheckboxGroup {
    pub(super) heading: Closure<String>,
    pub(super) description: Option<Closure<String>>,
    pub(super) options: Vec<CheckboxOption>,
}

impl CheckboxGroup {
    pub fn new(
        heading: impl IntoClosure<String>,
        options: impl IntoIterator<Item = CheckboxOption>,
    ) -> Self {
        Self {
            heading: heading.into_closure(),
            description: None,
            options: options.into_iter().collect(),
        }
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }
}

pub struct CheckboxList {
    pub(super) field: Field,
    pub(super) values: Vec<Closure<String>>,
    pub(super) options: Vec<CheckboxOption>,
    pub(super) options_resolver: Closure<Vec<CheckboxOption>>,
    pub(super) groups: Vec<CheckboxGroup>,
    pub(super) groups_resolver: Closure<Vec<CheckboxGroup>>,
    pub(super) searchable: Closure<bool>,
    pub(super) search_placeholder: Closure<String>,
    pub(super) bulk_toggleable: Closure<bool>,
    pub(super) select_all_label: Closure<String>,
    pub(super) deselect_all_label: Closure<String>,
    pub(super) grid: OptionGrid,
}

impl CheckboxList {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::CHECKBOX_LIST);
        field.assets = std::mem::take(&mut field.assets).styles([choice_style()]);
        Self {
            field,
            values: Vec::new(),
            options: Vec::new(),
            options_resolver: Closure::value(Vec::new()),
            groups: Vec::new(),
            groups_resolver: Closure::value(Vec::new()),
            searchable: Closure::value(false),
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            bulk_toggleable: Closure::value(false),
            select_all_label: crate::sdui::i18n::msg("sdui-select-all"),
            deselect_all_label: crate::sdui::i18n::msg("sdui-deselect-all"),
            grid: OptionGrid::default(),
        }
    }

    pub fn values(mut self, values: impl IntoIterator<Item = impl IntoClosure<String>>) -> Self {
        self.values = values.into_iter().map(IntoClosure::into_closure).collect();
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = CheckboxOption>) -> Self {
        self.options.extend(options);
        self.sync_option_labels();
        self
    }

    pub fn options_with(
        mut self,
        options: impl Fn(&ClosureCtx<'_>) -> Vec<CheckboxOption> + Send + Sync + 'static,
    ) -> Self {
        self.options_resolver = Closure::new(options);
        self.sync_option_labels();
        self
    }

    pub fn groups(mut self, groups: impl IntoIterator<Item = CheckboxGroup>) -> Self {
        self.groups.extend(groups);
        self.sync_option_labels();
        self
    }

    pub fn groups_with(
        mut self,
        groups: impl Fn(&ClosureCtx<'_>) -> Vec<CheckboxGroup> + Send + Sync + 'static,
    ) -> Self {
        self.groups_resolver = Closure::new(groups);
        self.sync_option_labels();
        self
    }

    /// 选项来源变化的 builder 都调用它，派生详情据此把取值换成选项文字。
    fn sync_option_labels(&mut self) {
        let (options, resolver) = (self.options.clone(), self.options_resolver.clone());
        let (groups, groups_resolver) = (self.groups.clone(), self.groups_resolver.clone());
        self.field.option_labels = Some(Closure::new(move |ctx| {
            let resolved_groups = groups_resolver.get(ctx);
            let resolved = resolver.get(ctx);
            options
                .iter()
                .chain(&resolved)
                .chain(groups.iter().flat_map(|group| &group.options))
                .chain(resolved_groups.iter().flat_map(|group| &group.options))
                .map(|option| (option.value.get(ctx), option.label.get(ctx)))
                .collect()
        }));
    }

    pub fn searchable(self) -> Self {
        self.searchable_if(true)
    }

    pub fn searchable_if(mut self, searchable: impl IntoClosure<bool>) -> Self {
        self.searchable = searchable.into_closure();
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.search_placeholder = placeholder.into_closure();
        self
    }

    /// 启用一键「全选 / 取消全选」按钮；分组模式下每个分组独立拥有全选开关，变更直接同步至 Livecell 字段状态。
    pub fn bulk_toggleable(self) -> Self {
        self.bulk_toggleable_if(true)
    }

    pub fn bulk_toggleable_if(mut self, enabled: impl IntoClosure<bool>) -> Self {
        self.bulk_toggleable = enabled.into_closure();
        self
    }

    /// 选项分成几列排布。列数缺省时保持单列，输出不带任何栅格属性。
    pub fn columns(mut self, columns: impl IntoClosure<u16>) -> Self {
        self.grid.set_columns(columns);
        self
    }

    /// 多列时的填充顺序，默认逐行铺开。
    pub fn grid_direction(mut self, direction: GridDirection) -> Self {
        self.grid.set_direction(direction);
        self
    }
}

field_builders!(CheckboxList);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulk_toggle_renders_in_field_header_outside_options_grid() {
        let html = CheckboxList::make("events")
            .label("采集转化事件清单")
            .bulk_toggleable()
            .columns(3)
            .options([
                CheckboxOption::new("visit", "访问"),
                CheckboxOption::new("register", "注册"),
                CheckboxOption::new("first_deposit", "首充"),
            ])
            .render_to_string();

        let header_pos = html
            .find("class=\"kxed-field-header\"")
            .expect("field header rendered");
        let toggle_pos = html
            .find("kxed-checkbox-bulk-toggle")
            .expect("bulk toggle rendered");
        let grid_pos = html
            .find("id=\"events-options\"")
            .expect("options grid rendered");

        assert!(
            header_pos < toggle_pos && toggle_pos < grid_pos,
            "bulk toggle must sit inside .kxed-field-header before options grid: {html}"
        );
        let toggle_tag = &html[html[..toggle_pos].rfind("<button").expect("button tag")..];
        let toggle_tag = &toggle_tag[..toggle_tag.find('>').expect("tag end")];
        assert!(
            toggle_tag.contains("kxed-button")
                && toggle_tag.contains("kxed-button-subtle")
                && toggle_tag.contains("data-kxed-size=\"xs\""),
            "bulk toggle must be a subtle xs Button: {toggle_tag}"
        );
        assert!(
            !html[grid_pos..].contains("kxed-checkbox-bulk-toggle"),
            "bulk toggle must not be inside .kxed-checkbox-list grid"
        );
        assert!(
            html.contains("x-data=\"kxedCheckboxBulk({")
                && html.contains("x-on:click=\"toggle()\"")
                && html.contains("x-text=\"label()\""),
            "bulk toggle must bind Alpine CSP controller methods: {html}"
        );
        assert!(
            !html.contains("(() =&gt;") && !html.contains("(() =>"),
            "bulk toggle must not emit Alpine-CSP-incompatible IIFE: {html}"
        );
    }

    #[test]
    fn grouped_bulk_toggle_uses_alpine_csp_controller_without_iife() {
        let html = CheckboxList::make("abilities")
            .bulk_toggleable()
            .groups([
                CheckboxGroup::new(
                    "Orders",
                    [
                        CheckboxOption::new("orders:read", "Read"),
                        CheckboxOption::new("orders:write", "Write"),
                    ],
                ),
                CheckboxGroup::new("Users", [CheckboxOption::new("users:read", "Read")]),
            ])
            .render_to_string();

        assert_eq!(
            html.matches("x-data=\"kxedCheckboxBulk({").count(),
            2,
            "each group must render its own kxedCheckboxBulk controller: {html}"
        );
        assert!(
            html.contains("x-on:click=\"toggle()\"") && html.contains("x-text=\"label()\""),
            "grouped bulk toggle must use controller methods: {html}"
        );
        assert!(
            !html.contains("(() =&gt;") && !html.contains("(() =>"),
            "grouped bulk toggle must not emit IIFE: {html}"
        );
        assert!(
            !html.contains("style=\""),
            "grouped checkbox list must use choice.css classes instead of inline style: {html}"
        );
    }
}
