//! 布局组件补充槽位：分节的紧凑与侧栏形态、折叠开关、标签页链接，
//! 以及向导步骤的图标、描述、动作条与阻挡提示。

use super::kind::ElementKind;

impl ElementKind {
    pub const SECTION_COMPACT: Self = Self::new("kxed-section-compact");
    pub const SECTION_ASIDE: Self = Self::new("kxed-section-aside");
    pub const SECTION_COLLAPSIBLE: Self = Self::new("kxed-section-collapsible");
    pub const SECTION_TOGGLE: Self = Self::new("kxed-section-toggle");
    pub const TAB_LINK: Self = Self::new("kxed-tab-link");
    pub const WIZARD_STEP: Self = Self::new("kxed-wizard-step");
    pub const WIZARD_STEP_ICON: Self = Self::new("kxed-wizard-step-icon");
    pub const WIZARD_STEP_TEXT: Self = Self::new("kxed-wizard-step-text");
    pub const WIZARD_STEP_LABEL: Self = Self::new("kxed-wizard-step-label");
    pub const WIZARD_STEP_DESCRIPTION: Self = Self::new("kxed-wizard-step-description");
    pub const WIZARD_ACTIONS: Self = Self::new("kxed-wizard-actions");
    pub const WIZARD_ERRORS: Self = Self::new("kxed-wizard-errors");
}
