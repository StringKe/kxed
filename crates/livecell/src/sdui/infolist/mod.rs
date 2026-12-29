//! Infolist：把一条记录渲染成只读详情。它不是字段的只读模式，chrome 是 `<dl>` 语义、label 在值上方，硬套表单外壳会产出错误的 DOM；取数与写入都不在这里发生。

mod boolean;
mod builders;
mod chrome;
mod code;
mod component;
mod date;
mod decorate;
mod derived;
mod descriptions;
mod key_values;
mod link;
mod list;
mod media;
mod money;
mod multi_money;
mod number;
mod render;
mod repeatable;
mod row_link;
mod split;
#[cfg(test)]
mod tests;
mod text;

pub use crate::sdui::schema::IconPosition;
pub use boolean::BooleanEntry;
pub use builders::{
    entry_builders, entry_common_builders, entry_slot_builder, entry_slot_builders,
};
pub use chrome::{Entry, EntryDefault, PreparedEntry};
#[cfg(feature = "fly")]
pub(crate) use chrome::{collect_declared_entry_names, collect_rendered_entry_names};
pub(crate) use chrome::{
    is_collecting_declared_entries, record_component_fields, record_projected_field,
};
pub use code::CodeEntry;
pub(crate) use code::write_language;
pub use component::Infolist;
pub use date::DateEntry;
pub(crate) use decorate::text_size_style;
pub use decorate::{EntryAlign, EntryWeight};
pub use descriptions::DescriptionsLayout;
pub use key_values::KeyValuesEntry;
pub use link::UrlEntry;
pub use list::ListEntry;
pub use media::{ColorEntry, IconEntry, ImageEntry};
pub use money::MoneyEntry;
pub use multi_money::MultiMoneyEntry;
pub use number::NumberEntry;
pub(crate) use render::write_copy_button;
pub use repeatable::{RepeatableColumn, RepeatableEntry};
#[cfg(feature = "fly")]
pub(crate) use row_link::{row_link, write_cell, write_row_title};
pub use split::Split;
pub use text::TextEntry;

use crate::sdui::RenderSink;

/// 一个 entry 的合同：交出 chrome 供 `<dl>` 外壳使用，再按已解析的取值渲染值本身。第三方 entry 实现它就能与内置 entry 混排，主题槽位用 `ElementKind::new` 自行声明，链式 builder 用 `entry_builders!` 生成。
pub trait InfolistEntry: Send + Sync + 'static {
    fn entry(&self) -> &Entry;

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>);

    /// 条目自己把复制键放进内部相对定位容器（如代码块、JSON 块）时返回 `true`，外壳不再在值行外额外追加复制键。
    fn has_own_copy_button(&self) -> bool {
        false
    }
}

impl InfolistEntry for Box<dyn InfolistEntry> {
    fn entry(&self) -> &Entry {
        (**self).entry()
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        (**self).value(prepared, sink);
    }

    fn has_own_copy_button(&self) -> bool {
        (**self).has_own_copy_button()
    }
}

/// 异构详情条目集合宏，免去手动装箱与类型擦除样板。
#[macro_export]
macro_rules! entries {
    () => {
        ::std::vec::Vec::<::std::boxed::Box<dyn $crate::sdui::InfolistEntry>>::new()
    };
    ($($entry:expr),+ $(,)?) => {
        ::std::vec![$(::std::boxed::Box::new($entry) as ::std::boxed::Box<dyn $crate::sdui::InfolistEntry>),+]
    };
}
