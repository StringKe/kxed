//! 跨页导航在途时内容区的占位形状。链接与导航条目写成 `data-kxed-skeleton`，runtime 在往返超过 `--kxed-delay-progress` 后据此换上与真实页面同形的占位；没声明的链接用通用页面形状（页头加两张卡片）。

use crate::sdui::{AttrBag, AttrBagExt};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteSkeleton {
    /// 页头、一行工具条与一张普通表格卡，订单、客户这类只读流水。
    List,
    /// 同 `List`，表格每行有勾选框。
    ListSelectable,
    /// 同 `List`，表格首列带缩略图，商品列表这类。
    ListMedia,
    /// 同 `List`，表格每行有勾选框，首列也带缩略图。
    ListMediaSelectable,
    /// 页头、一个搜索框与一张普通表格，树形表格这类没有筛选器的列表。
    ListSearch,
    /// 页头、单栏输入框字段卡与操作条。
    Form,
    /// 页头、页签条、带标题说明的字段卡（含富文本高度的字段）与操作条，店铺设置这类分页签的表单。
    TabbedForm,
    /// 页头（状态徽标与操作）、三列描述卡、明细表卡与两张并排的记录卡。
    Detail,
    /// 页头（范围切换）、一排指标卡，其后是并排的图表卡与列表卡。
    Dashboard,
    /// 从真实声明推出的形状：`Table::route_skeleton` 给出列表的，`RouteSkeleton::form` 给出表单的，Fly 的 Resource 给出自己四个页面的。内容是框架内部格式，不要手写。
    Shape(Arc<str>),
}

impl RouteSkeleton {
    /// 与这份表单同形的占位：分节、栏数、跨列与字段高度都取自 `schema`，条件字段按空表单判断。设置页这类自定义页面在 `skeleton()` 里返回它。
    #[cfg(feature = "fly")]
    pub fn form(schema: &crate::sdui::Schema) -> Self {
        Self::form_with_tabs(0, schema)
    }

    /// 同 [`Self::form`]，表单上方另有一条独立的页签（`PageTabs`）。页签数取自数据时写常见的个数。
    #[cfg(feature = "fly")]
    pub fn form_with_tabs(tabs: usize, schema: &crate::sdui::Schema) -> Self {
        let body = crate::sdui::schema::shape::of(schema, &serde_json::json!({}));
        let tabs = if tabs == 0 {
            String::new()
        } else {
            format!("p{tabs}")
        };
        Self::Shape(format!("form/{tabs}{body}").into())
    }

    pub fn token(&self) -> &str {
        match self {
            Self::List => "list",
            Self::ListSelectable => "list-select",
            Self::ListMedia => "list-media",
            Self::ListMediaSelectable => "list-media-select",
            Self::ListSearch => "list-search",
            Self::Form => "form",
            Self::TabbedForm => "form-tabs",
            Self::Detail => "detail",
            Self::Dashboard => "dashboard",
            Self::Shape(shape) => shape,
        }
    }
}

/// 给链接写占位声明：未声明时原样返回。
pub(crate) fn declare(attrs: AttrBag, skeleton: Option<&RouteSkeleton>) -> AttrBag {
    match skeleton {
        Some(skeleton) => attrs.data("kxed-skeleton", skeleton.token()),
        None => attrs,
    }
}
