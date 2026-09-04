use super::{Closure, ClosureCtx, IntoClosure};

macro_rules! theme_closure {
    ($type:ty) => {
        impl<F> IntoClosure<$type> for F
        where
            F: Fn(&ClosureCtx<'_>) -> $type + Send + Sync + 'static,
        {
            fn into_closure(self) -> Closure<$type> {
                Closure::new(self)
            }
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Primary,
    Gray,
    Success,
    Warning,
    Danger,
}

impl Color {
    pub const fn class(self) -> &'static str {
        match self {
            Self::Primary => "kxed-button-primary",
            Self::Gray => "kxed-button-gray",
            Self::Success => "kxed-button-success",
            Self::Warning => "kxed-button-warning",
            Self::Danger => "kxed-button-danger",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub const fn class(self) -> &'static str {
        match self {
            Self::Small => "kxed-button-sm",
            Self::Medium => "kxed-button-md",
            Self::Large => "kxed-button-lg",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Filled,
    Outlined,
    Ghost,
}

impl Variant {
    pub const fn class(self) -> Option<&'static str> {
        match self {
            Self::Filled => None,
            Self::Outlined => Some("kxed-button-outlined"),
            Self::Ghost => Some("kxed-button-ghost"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementKind {
    Field,
    FieldHeader,
    Label,
    Hint,
    Helper,
    Error,
    Required,
    InputWrap,
    Affix,
    Input,
    TextInput,
    Textarea,
    Select,
    SelectPanel,
    SelectList,
    SelectOption,
    SelectStatus,
    SelectMore,
    Wizard,
    WizardList,
    WizardPanel,
    Checkbox,
    CheckboxField,
    CheckboxList,
    OptionsInline,
    OptionsSearch,
    Radio,
    RadioGroup,
    Toggle,
    ToggleField,
    ColorInput,
    Placeholder,
    Slider,
    TagsInput,
    Tag,
    KeyValue,
    KeyValueRow,
    KeyValueAdd,
    KeyValueDelete,
    Repeater,
    RepeaterItem,
    RepeaterHeader,
    RepeaterActions,
    RepeaterAdd,
    Builder,
    BuilderBlock,
    BuilderHeader,
    BuilderActions,
    BuilderTypes,
    ToggleButtons,
    ToggleButton,
    Section,
    SectionHeader,
    SectionDescription,
    SectionBody,
    Fieldset,
    FieldsetBody,
    Grid,
    Group,
    Tabs,
    TabList,
    Tab,
    TabPanel,
    Button,
    Link,
    PasswordReveal,
}

impl ElementKind {
    pub const fn default_classes(self) -> &'static str {
        match self {
            Self::Field => "kxed-field",
            Self::FieldHeader => "kxed-field-header",
            Self::Label => "kxed-label",
            Self::Hint => "kxed-hint",
            Self::Helper => "kxed-helper",
            Self::Error => "kxed-error",
            Self::Required => "kxed-required",
            Self::InputWrap => "kxed-input-wrap",
            Self::Affix => "kxed-affix",
            Self::Input => "kxed-input",
            Self::TextInput => "kxed-text-input",
            Self::Textarea => "kxed-textarea",
            Self::Select => "kxed-select",
            Self::SelectPanel => "kxed-select-panel",
            Self::SelectList => "kxed-select-list",
            Self::SelectOption => "kxed-select-option",
            Self::SelectStatus => "kxed-select-status",
            Self::SelectMore => "kxed-select-more",
            Self::Wizard => "kxed-wizard",
            Self::WizardList => "kxed-wizard-list",
            Self::WizardPanel => "kxed-wizard-panel",
            Self::Checkbox => "kxed-checkbox",
            Self::CheckboxField => "kxed-checkbox-field",
            Self::CheckboxList => "kxed-checkbox-list",
            Self::OptionsInline => "kxed-options-inline",
            Self::OptionsSearch => "kxed-options-search",
            Self::Radio => "kxed-radio",
            Self::RadioGroup => "kxed-radio-group",
            Self::Toggle => "kxed-toggle",
            Self::ToggleField => "kxed-toggle-field",
            Self::ColorInput => "kxed-color-input",
            Self::Placeholder => "kxed-placeholder",
            Self::Slider => "kxed-slider",
            Self::TagsInput => "kxed-tags-input",
            Self::Tag => "kxed-tag",
            Self::KeyValue => "kxed-key-value",
            Self::KeyValueRow => "kxed-key-value-row",
            Self::KeyValueAdd => "kxed-key-value-add",
            Self::KeyValueDelete => "kxed-key-value-delete",
            Self::Repeater => "kxed-repeater",
            Self::RepeaterItem => "kxed-repeater-item",
            Self::RepeaterHeader => "kxed-repeater-header",
            Self::RepeaterActions => "kxed-repeater-actions",
            Self::RepeaterAdd => "kxed-repeater-add",
            Self::Builder => "kxed-builder",
            Self::BuilderBlock => "kxed-builder-block",
            Self::BuilderHeader => "kxed-builder-header",
            Self::BuilderActions => "kxed-builder-actions",
            Self::BuilderTypes => "kxed-builder-types",
            Self::ToggleButtons => "kxed-toggle-buttons",
            Self::ToggleButton => "kxed-toggle-button",
            Self::Section => "kxed-section",
            Self::SectionHeader => "kxed-section-header",
            Self::SectionDescription => "kxed-section-description",
            Self::SectionBody => "kxed-section-body",
            Self::Fieldset => "kxed-fieldset",
            Self::FieldsetBody => "kxed-fieldset-body",
            Self::Grid => "kxed-grid",
            Self::Group => "kxed-group",
            Self::Tabs => "kxed-tabs",
            Self::TabList => "kxed-tab-list",
            Self::Tab => "kxed-tab",
            Self::TabPanel => "kxed-tab-panel",
            Self::Button => "kxed-button",
            Self::Link => "kxed-link",
            Self::PasswordReveal => "kxed-button kxed-button-ghost kxed-button-sm",
        }
    }
}

theme_closure!(Color);
theme_closure!(Size);
theme_closure!(Variant);
