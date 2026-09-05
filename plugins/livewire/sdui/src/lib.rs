//! kxed Server-Driven UI framework 的 schema 层：`Schema` 声明契约、字段、布局、动作与
//! `ElementKind` 主题槽位。runtime 层 `kxed-livewire` 在这里整体 re-export，只依赖本 crate
//! 即可写完整页面。

pub mod actions;
pub mod fields;
pub mod infolist;
pub mod layouts;
mod render;
pub mod schema;
pub mod table;
pub mod value;
pub mod widget;

#[cfg(test)]
mod product_tests;

pub use kxed_livewire::*;

pub use actions::{
    modal_field, modal_scope, Action, ActionChrome, ActionGroup, ActionGroupAlignment, Button,
    CreateAction, DeleteAction, EditAction, Link, Modal, ReplicateAction, ViewAction,
    MODAL_FIELD_ROOT,
};
pub use fields::{
    Builder, BuilderBlock, BuilderType, Checkbox, CheckboxList, CheckboxOption, ColorPicker,
    DatePicker, DateTimePicker, FileUpload, Hidden, KeyValue, KeyValueEntry, NumberInput,
    Placeholder, Radio, RadioOption, Repeater, RepeaterItem, Select, SelectOption, Slider,
    TagsInput, TextInput, Textarea, TimePicker, Toggle, ToggleButtonOption, ToggleButtons,
};
pub use infolist::{
    BooleanEntry, CodeEntry, ColorEntry, Entry, EntryAlign, EntryDefault, EntrySize, EntryWeight,
    IconEntry, ImageEntry, Infolist, InfolistEntry, KeyValuesEntry, ListEntry, PreparedEntry,
    RepeatableEntry, Split, TextEntry, UrlEntry,
};
pub use layouts::{Fieldset, Grid, Group, Section, Step, Tab, Tabs, Wizard};
pub use render::SchemaRender;
pub use schema::dehydrate::Value;
pub use schema::{
    AsField, Closure, ClosureCtx, Color, ColumnSpan, Dehydrate, Dehydrator, ElementKind, Field,
    FieldChrome, FieldSlots, IconPosition, IntoClosure, IntoSchema, LiveBinding, PreparedField,
    Rule, Schema, SchemaComponent, SchemaNode, SchemaSource, Size, StateAttributes, StateAttrs,
    StateTrigger, TextTransform, ThemeMode, Validator, Variant,
};
pub use table::{
    record_loader, selected_keys, CheckboxColumn, ColorColumn, Column, ColumnAlign, ColumnEdit,
    ColumnOption, CustomFilter, DateRangeFilter, FilterOption, IconColumn, ImageColumn, LoadStatus,
    MemoryRecords, PreparedColumn, PreparedFilter, Record, RecordError, RecordFuture, RecordGroup,
    RecordLink, RecordLoader, RecordPage, RecordSource, SelectColumn, SelectFilter, SortDirection,
    Table, TableColumn, TableEdit, TableEvent, TableFilter, TableGroup, TableQuery, TableReorder,
    TableSort, TableState, TableUrl, TernaryFilter, TextColumn, TextInputColumn, ToggleColumn,
    DEFAULT_PER_PAGE, KEY_COLUMNS, KEY_GROUP, KEY_GROUP_DIRECTION, MAX_PER_PAGE, REORDER_SEGMENT,
    SEARCH_PREFIX,
};
pub use value::{cell_text, css_color, truncate, truthy};
pub use widget::{
    render_widget, svg_number, tick_label, Bounds, ChartKind, ChartSeries, ChartWidget, Plot, Stat,
    StatWidget, Widget, WidgetChrome, Widgets,
};

use kxed_livewire::elements::*;
