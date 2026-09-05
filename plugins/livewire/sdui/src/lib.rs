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

pub use actions::{Action, Button, Link, Modal};
pub use fields::{
    Builder, BuilderBlock, BuilderType, Checkbox, CheckboxList, CheckboxOption, ColorPicker,
    DatePicker, DateTimePicker, FileUpload, Hidden, KeyValue, KeyValueEntry, NumberInput,
    Placeholder, Radio, RadioOption, Repeater, RepeaterItem, Select, SelectOption, Slider,
    TagsInput, TextInput, Textarea, TimePicker, Toggle, ToggleButtonOption, ToggleButtons,
};
pub use infolist::{
    ColorEntry, Entry, IconEntry, ImageEntry, Infolist, InfolistEntry, ListEntry, PreparedEntry,
    RepeatableEntry, TextEntry,
};
pub use layouts::{Fieldset, Grid, Group, Section, Step, Tab, Tabs, Wizard};
pub use render::SchemaRender;
pub use schema::{
    Closure, ClosureCtx, Color, ElementKind, Field, FieldChrome, IntoClosure, IntoSchema,
    LiveBinding, PreparedField, Schema, SchemaComponent, SchemaNode, SchemaSource, Size, Variant,
};
pub use table::{
    record_loader, selected_keys, CheckboxColumn, ColorColumn, Column, ColumnAlign, ColumnEdit,
    ColumnOption, IconColumn, ImageColumn, LoadStatus, MemoryRecords, PreparedColumn, Record,
    RecordError, RecordFuture, RecordLoader, RecordPage, RecordSource, SelectColumn, SortDirection,
    Table, TableColumn, TableEdit, TableEvent, TableQuery, TableSort, TableState, TableUrl,
    TextColumn, TextInputColumn, ToggleColumn, DEFAULT_PER_PAGE, MAX_PER_PAGE,
};
pub use value::{cell_text, css_color, truncate, truthy};
pub use widget::{
    render_widget, svg_number, tick_label, Bounds, ChartKind, ChartSeries, ChartWidget, Plot, Stat,
    StatWidget, Widget, WidgetChrome, Widgets,
};

use kxed_livewire::elements::*;
