use crate::block::DynamicSlot;
use crate::buffer::{AttrBag, AttrStr, HtmlBuffer};
use std::borrow::Cow;
use std::fmt::Display;

/// 属性展开适配器（供 `view!` 宏处理 `..attrs`，同时支持 `AttrBag`、`&AttrBag`、`Option<AttrBag>` 与 `Option<&AttrBag>`）。
pub trait RenderAttrs {
    fn write_attrs_to(&self, buf: &mut HtmlBuffer);
    fn to_attr_bag(&self) -> AttrBag;
}

impl RenderAttrs for AttrBag {
    #[inline]
    fn write_attrs_to(&self, buf: &mut HtmlBuffer) {
        self.write_to(buf);
    }

    #[inline]
    fn to_attr_bag(&self) -> AttrBag {
        self.clone()
    }
}

impl<T: RenderAttrs + ?Sized> RenderAttrs for &T {
    #[inline]
    fn write_attrs_to(&self, buf: &mut HtmlBuffer) {
        (**self).write_attrs_to(buf);
    }

    #[inline]
    fn to_attr_bag(&self) -> AttrBag {
        (**self).to_attr_bag()
    }
}

impl<T: RenderAttrs> RenderAttrs for Option<T> {
    #[inline]
    fn write_attrs_to(&self, buf: &mut HtmlBuffer) {
        if let Some(inner) = self {
            inner.write_attrs_to(buf);
        }
    }

    #[inline]
    fn to_attr_bag(&self) -> AttrBag {
        match self {
            Some(inner) => inner.to_attr_bag(),
            None => AttrBag::new(),
        }
    }
}

/// 可选属性值归一化 trait（供 `view!` 宏处理 `attr=expr` 与 `attr=Option<T>`，按借用求值避免在 `Fn` 闭包内发生 move）。
pub trait IntoOptionalAttr {
    #[allow(clippy::wrong_self_convention)]
    fn into_optional_attr(&self) -> Option<String>;

    /// 生成 `DynamicSlot`（整数零堆分配，其余回退至 `DynamicSlot::Attr`）。
    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::Attr {
            name: AttrStr::from_static(name),
            value: self.into_optional_attr(),
        }
    }
}

impl<T: IntoOptionalAttr + ?Sized> IntoOptionalAttr for &T {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        (**self).into_optional_attr()
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        (**self).to_attr_slot(name)
    }
}

impl IntoOptionalAttr for str {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_owned())
    }
}

impl IntoOptionalAttr for String {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.clone())
    }
}

impl IntoOptionalAttr for Cow<'_, str> {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.as_ref().to_owned())
    }
}

impl<T: Display> IntoOptionalAttr for Option<T> {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        self.as_ref().map(ToString::to_string)
    }
}

macro_rules! scalar_attrs {
    ($($ty:ty $(=> $slot:ident($wide:ty))?),+ $(,)?) => {$(
        impl IntoOptionalAttr for $ty {
            #[inline]
            fn into_optional_attr(&self) -> Option<String> {
                Some(self.to_string())
            }

            $(
                #[inline]
                fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
                    DynamicSlot::$slot {
                        name: AttrStr::from_static(name),
                        value: *self as $wide,
                    }
                }
            )?
        }
    )+};
}

scalar_attrs! {
    u8 => AttrUInt(u64),
    u16 => AttrUInt(u64),
    u32 => AttrUInt(u64),
    u64 => AttrUInt(u64),
    usize => AttrUInt(u64),
    i8 => AttrInt(i64),
    i16 => AttrInt(i64),
    i32 => AttrInt(i64),
    i64 => AttrInt(i64),
    isize => AttrInt(i64),
    u128, i128, f32, f64, char,
}

impl IntoOptionalAttr for bool {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        if *self {
            Some(String::new())
        } else {
            None
        }
    }
}
