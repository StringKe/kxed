//! 主题层：语义色、尺寸、变体、深色模式控制面与 `ElementKind` 槽位表。
//! 槽位常量按渲染域拆成子 module，`impl ElementKind` 可以分布在同一 crate 的任意 module，
//! 因此公共路径仍是 `crate::ElementKind`，调用方不感知拆分。

use super::{Closure, ClosureCtx, IntoClosure};

mod account;
mod action;
mod choice;
mod collection;
mod color;
mod datetime;
mod editor;
mod field;
mod fileupload;
mod icon;
mod infolist;
mod kind;
mod layout;
mod layouts;
mod mode;
mod notification;
mod panel;
mod resource;
mod sizing;
mod table;
mod table_column;
mod widget;

pub use color::Color;
pub use icon::IconPosition;
pub use kind::ElementKind;
pub use mode::ThemeMode;
pub use sizing::{Size, Variant};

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

theme_closure!(Color);
theme_closure!(Size);
theme_closure!(Variant);
