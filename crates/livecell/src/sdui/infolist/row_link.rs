//! 明细表与卡片表的整行入口：与普通表格同一套 `RecordLink`，链接只包住主列那一格。

use crate::sdui::i18n::MessageArg;
use crate::sdui::schema::{Closure, ClosureCtx};
use crate::sdui::{AttrBag, RecordLink, RenderSink, RenderSsr, render_with_assets};

/// `record_url` 在这一行的链接；没有声明、地址为空或被 scheme 白名单拒绝时是空链接。
pub(crate) fn row_link(record_url: Option<&Closure<String>>, row: &ClosureCtx<'_>) -> RecordLink {
    match record_url.map(|url| url.get(row)) {
        Some(url) if !url.is_empty() => RecordLink::url(&url, false).for_row(),
        _ => RecordLink::default(),
    }
}

/// 行标题格写 `<th scope="row">`，其余写 `<td>`。
pub(crate) fn write_cell(
    row_header: bool,
    attrs: AttrBag,
    content: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| content.render_to(s));
    if row_header {
        let attrs = attrs.attr("scope", "row");
        sink.render(crate::view! { <th ..&attrs>{&body}</th> });
    } else {
        sink.render(crate::view! { <td ..&attrs>{&body}</td> });
    }
}

/// 写出主列那一格的内容并套上整行链接，`number` 是从 1 起的行号。内容自带链接或按钮时原样写出。
pub(crate) fn write_row_title(
    link: &RecordLink,
    number: usize,
    ctx: &ClosureCtx<'_>,
    content: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    if link.is_empty() {
        content(sink);
        return;
    }
    let (html, assets) = render_with_assets(&content);
    sink.assets.extend_assets(&assets);
    // 交互元素不能嵌套。
    if html.contains("<a ") || html.contains("<button") {
        sink.buf.push_raw(&html);
        return;
    }
    // 空值只剩占位符号，另给读屏一个链接名称。
    let unnamed = html.is_empty()
        || html.contains("kxed-infolist-placeholder")
        || html.contains("kxed-cell-empty");
    let name = unnamed.then(|| {
        ctx.sdui_with(
            "sdui-table-open-row",
            &[("key", MessageArg::Text(number.to_string()))],
        )
    });
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        s.buf.push_raw(&html);
        if let Some(name) = &name {
            s.render(crate::view! { <span class="kxed-sr-only">{name}</span> });
        }
    });
    link.wrap(body, sink);
}
