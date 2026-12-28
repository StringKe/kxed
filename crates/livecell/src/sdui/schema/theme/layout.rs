//! 布局域槽位：分节、栅格、分组、标签页与可增删的集合容器。

use super::kind::ElementKind;

impl ElementKind {
    pub const SECTION: Self = Self::new("kxed-section");
    pub const SECTION_HEADER: Self = Self::new("kxed-section-header");
    pub const SECTION_DESCRIPTION: Self = Self::new("kxed-section-description");
    pub const SECTION_BODY: Self = Self::new("kxed-section-body");
    pub const SECTION_FOOTER: Self = Self::new("kxed-section-footer");
    pub const FIELDSET: Self = Self::new("kxed-fieldset");
    pub const FIELDSET_BODY: Self = Self::new("kxed-fieldset-body");
    pub const FIELDSET_COMPACT: Self = Self::new("kxed-fieldset-compact");
    pub const GRID: Self = Self::new("kxed-grid");
    pub const GROUP: Self = Self::new("kxed-group");
    pub const STACK: Self = Self::new("kxed-stack");
    pub const TABS: Self = Self::new("kxed-tabs");
    pub const TABS_COMPACT: Self = Self::new("kxed-tabs-compact");
    pub const TABS_CONTAINED: Self = Self::new("kxed-tabs-contained");
    pub const TAB_LIST: Self = Self::new("kxed-tab-list");
    pub const TAB: Self = Self::new("kxed-tab");
    pub const TAB_BADGE: Self = Self::new("kxed-tab-badge");
    pub const TAB_ICON: Self = Self::new("kxed-tab-icon");
    pub const TAB_PANEL: Self = Self::new("kxed-tab-panel");
    pub const WIZARD: Self = Self::new("kxed-wizard");
    pub const WIZARD_LIST: Self = Self::new("kxed-wizard-list");
    pub const WIZARD_PANEL: Self = Self::new("kxed-wizard-panel");
    pub const REPEATER: Self = Self::new("kxed-repeater");
    pub const REPEATER_ITEM: Self = Self::new("kxed-repeater-item");
    pub const REPEATER_HEADER: Self = Self::new("kxed-repeater-header");
    pub const REPEATER_ACTIONS: Self = Self::new("kxed-repeater-actions kxed-button-group");
    pub const BUILDER: Self = Self::new("kxed-builder");
    pub const BUILDER_BLOCK: Self = Self::new("kxed-builder-block");
    pub const BUILDER_HEADER: Self = Self::new("kxed-builder-header");
    pub const BUILDER_ACTIONS: Self = Self::new("kxed-builder-actions kxed-button-group");
    pub const BUILDER_TYPES: Self = Self::new("kxed-builder-types kxed-button-group");
    pub const SECTION_COMPACT: Self = Self::new("kxed-section-compact");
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
