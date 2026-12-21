//! 工具栏与编辑区之间的行内面板（链接、图片替代文字与表格操作），以及状态行下的清空按钮。这些控件不带 `name` 与 `data-livecell-*`，不会被当成字段收集。

use super::RichText;
use crate::sdui::fields::{render_button, text_button};
use crate::sdui::schema::{ClosureCtx, ElementKind, Size};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink};

pub(super) fn render_link(field: &RichText, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let url_label = field.url_label.get(ctx);
    let placeholder = field.url_placeholder.get(ctx);
    let target_label = field.target_label.as_ref().map(|label| label.get(ctx));
    let targets = field.policy.targets(ctx);
    let link_label = field.link_label.get(ctx);
    let unlink_label = field.unlink_label.get(ctx);
    let targets_ref = &targets;
    let link_ref = link_label.as_str();
    let unlink_ref = unlink_label.as_str();
    sink.render(view! {
        <div ..panel("linkOpen")>
            @if let Some(target_label) = &target_label {
                <select
                    class={ElementKind::SELECT.default_classes()}
                    x-ref="linkTarget"
                    aria-label={target_label.as_str()}
                    x-on:change="pickTarget()"
                >
                    <option value="">{url_label.as_str()}</option>
                    @for (index, (value, label)) in targets_ref.iter().enumerate() key=index {
                        <option value={value.as_str()}>{label.as_str()}</option>
                    }
                </select>
            }
            <input
                type="text"
                inputmode="url"
                class={ElementKind::INPUT.default_classes()}
                x-ref="linkUrl"
                aria-label={url_label.as_str()}
                placeholder={placeholder.as_str()}
                x-bind:disabled="usingTarget"
                x-on:keydown.enter="applyLink($event)"
            >
            {Lazy::new(|s| {
                action_button(link_ref, "applyLink()", s);
                action_button(unlink_ref, "removeLink()", s);
            })}
            <span class="kxed-rich-text-panel-error" role="alert" x-show="linkError" x-cloak="">
                {ctx.sdui("sdui-richtext-url-invalid")}
            </span>
        </div>
    });
}

pub(super) fn render_alt(ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let label = ctx.sdui("sdui-richtext-image-alt");
    let apply = ctx.sdui("sdui-richtext-apply");
    let apply_ref = apply.as_str();
    // 长度上限与解析器对 alt 的限制相同，超出时在输入时就截住。
    sink.render(view! {
        <div ..panel("altOpen")>
            <input
                type="text"
                class={ElementKind::INPUT.default_classes()}
                x-ref="imageAlt"
                aria-label={label.as_str()}
                maxlength="512"
                x-on:keydown.enter="applyAlt($event)"
            >
            {Lazy::new(|s| action_button(apply_ref, "applyAlt()", s))}
        </div>
    });
}

/// 光标在表格里时出现的行内面板。插入到上限、删到只剩一行或一列时按钮禁用，判定在组件里算好放进 `tableOff`。
pub(super) fn render_table(ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    const ACTIONS: [(&str, &str, Option<&str>); 8] = [
        (
            "sdui-richtext-row-above",
            "editTable('rowAbove')",
            Some("tableOff.addRow"),
        ),
        (
            "sdui-richtext-row-below",
            "editTable('rowBelow')",
            Some("tableOff.addRow"),
        ),
        (
            "sdui-richtext-row-delete",
            "editTable('deleteRow')",
            Some("tableOff.deleteRow"),
        ),
        (
            "sdui-richtext-column-left",
            "editTable('columnLeft')",
            Some("tableOff.addColumn"),
        ),
        (
            "sdui-richtext-column-right",
            "editTable('columnRight')",
            Some("tableOff.addColumn"),
        ),
        (
            "sdui-richtext-column-delete",
            "editTable('deleteColumn')",
            Some("tableOff.deleteColumn"),
        ),
        (
            "sdui-richtext-header-row",
            "editTable('toggleHeader')",
            None,
        ),
        (
            "sdui-richtext-table-delete",
            "editTable('deleteTable')",
            None,
        ),
    ];
    let attrs = panel("inTable")
        .role("group")
        .aria("label", ctx.sdui("sdui-richtext-table-actions"))
        // 按下按钮时留住编辑区的选区，连续增删行列不用回到表格里再点一次。
        .attr("x-on:mousedown", "hold($event)");
    sink.render(view! {
        <div ..attrs>
            {Lazy::new(|s| {
                for (label, call, off) in ACTIONS {
                    let mut button = text_button(&ctx.sdui(label), Size::Xs)
                        .alpine("x-on:click", call);
                    if let Some(off) = off {
                        button = button.alpine("x-bind:disabled", off);
                    }
                    render_button(&button, s);
                }
            })}
        </div>
    });
}

fn panel(open: &str) -> AttrBag {
    AttrBag::new()
        .class("kxed-rich-text-panel")
        .attr("x-show", open)
        .attr("x-cloak", "")
        // 回车与 Esc 都带事件进组件：输入法组字时这两个键是在确认或取消候选词，组件据此不应用也不关面板。
        .attr("x-on:keydown.escape.stop", "closePanel($event)")
        // 面板里填的内容点了应用才算改动，不能冒泡出去把表单标成未保存。
        .attr("x-on:input.stop", "")
        .attr("x-on:change.stop", "")
}

/// 状态行下的清空按钮。存量内容超出当前工具表时编辑器锁定，校验也过不了，清空是用户让表单重新能保存的唯一出路。
pub(super) fn render_clear(ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let button = text_button(&ctx.sdui("sdui-richtext-clear-content"), Size::Xs)
        .class("kxed-rich-text-clear")
        .alpine("x-show", "unsupported")
        .alpine("x-cloak", "")
        .alpine("x-on:click", "clearContent()");
    render_button(&button, sink);
}

fn action_button(label: &str, call: &'static str, sink: &mut RenderSink<'_>) {
    render_button(
        &text_button(label, Size::Xs).alpine("x-on:click", call),
        sink,
    );
}
