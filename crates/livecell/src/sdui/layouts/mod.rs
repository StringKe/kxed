//! 布局组件：分节、折叠面板、栅格、分组、熔接控件组、分栏、标签页与向导。全部布局共用同一套响应式变量与 `column_span`，断点只有 layout.css 里那一套；表单默认两列另按容器宽度回落，同在 layout.css。

mod builders;
mod collapse;
mod containers;
mod fused;
mod group;
mod localized_tabs;
pub(crate) mod query;
mod section;
mod span;
mod tabs;
#[cfg(test)]
mod tests;
mod wizard;

pub use builders::{layout_columns_builders, layout_span_builders};
pub use collapse::{COLLAPSE_FIELD_ROOT, Collapse, CollapseChange, CollapsePanel};
pub use containers::{Fieldset, Grid};
pub use fused::FusedGroup;
pub use group::{FlexAlign, FlexJustify, Group, Stack};
pub use localized_tabs::{LocalizedLocale, LocalizedTabs};
pub(crate) use section::toggled;
pub use section::{SECTION_FIELD_ROOT, Section};
pub use span::GridColumns;
pub(crate) use span::{effective_condition, token};
pub use tabs::{TAB_KEY, Tab, TabPlacement, Tabs, TabsType, tab_url_key};
pub use wizard::{
    FlowStep, FlowSteps, Step, StepStatus, StepsVariant, Wizard, WizardPosition, observe_wizard,
};

/// `Split` 收任意 `SchemaComponent`，表单字段、只读 entry 与自定义组件能排在同一行，因此它同时是 infolist 的分栏与布局层的分栏，两处指向同一个类型。
pub use crate::sdui::infolist::Split;

crate::sdui::schema::impl_schema_render!(
    Collapse,
    Fieldset,
    FusedGroup,
    Grid,
    Group,
    LocalizedTabs,
    Section,
    Stack,
    Tabs,
    Wizard
);
