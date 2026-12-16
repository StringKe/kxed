//! 布局组件：分节、折叠面板、栅格、分组、熔接控件组、分栏、标签页与向导。全部布局共用同一套响应式变量与 `column_span`，断点只有 layout.css 里那一套。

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
pub use collapse::{Collapse, CollapseChange, CollapsePanel, COLLAPSE_FIELD_ROOT};
pub use containers::{Fieldset, Grid};
pub use fused::FusedGroup;
pub use group::{FlexAlign, FlexJustify, Group, Stack};
pub use localized_tabs::{LocalizedLocale, LocalizedTabs};
pub use section::{Section, SECTION_FIELD_ROOT};
pub(crate) use span::token;
pub use span::GridColumns;
pub use tabs::{tab_url_key, Tab, TabPlacement, Tabs, TabsType, TAB_KEY};
pub use wizard::{
    observe_wizard, FlowStep, FlowSteps, Step, StepStatus, StepsVariant, Wizard, WizardPosition,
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
