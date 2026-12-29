//! 可拖拽树的键盘移动菜单：上移、下移、移到上一级、移入前一个同级之下，都换算成拖拽同一份 `$move` 的目标与落点。开合与按键沿用 SDUI Menu 的 `kxedMenu`。

use crate::sdui::directive::Directive;
use crate::sdui::menu::{PANEL_REF, STATE, TRIGGER_REF};
use crate::sdui::overlay::{DROPDOWN_TRANSITION, state_key};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::tree::DropPosition;
use crate::sdui::tree::node::TreeNode;
use crate::sdui::{AttrBag, Lazy, RenderSink, RenderSsr, view};

pub(crate) struct MoveLabels {
    open: String,
    up: String,
    down: String,
    outdent: String,
    indent: String,
    first: String,
    last: String,
    root: String,
    no_previous: String,
    previous_leaf: String,
    previous_unloaded: String,
    moved: String,
    failed: String,
}

impl MoveLabels {
    pub(crate) fn new(ctx: &ClosureCtx<'_>) -> Self {
        Self {
            open: ctx.sdui("sdui-tree-move"),
            up: ctx.sdui("sdui-move-up"),
            down: ctx.sdui("sdui-move-down"),
            outdent: ctx.sdui("sdui-tree-outdent"),
            indent: ctx.sdui("sdui-tree-indent"),
            first: ctx.sdui("sdui-tree-at-first"),
            last: ctx.sdui("sdui-tree-at-last"),
            root: ctx.sdui("sdui-tree-at-root"),
            no_previous: ctx.sdui("sdui-tree-no-previous"),
            previous_leaf: ctx.sdui("sdui-tree-previous-leaf"),
            previous_unloaded: ctx.sdui("sdui-tree-previous-unloaded"),
            moved: ctx.sdui("sdui-tree-moved"),
            failed: ctx.sdui("sdui-tree-move-failed"),
        }
    }
}

/// 节点在页面上的父节点与前后同级；搜索过滤掉的同级不算。
#[derive(Clone, Copy)]
pub(super) struct Around<'a> {
    pub parent: Option<&'a str>,
    pub previous: Option<&'a TreeNode>,
    pub next: Option<&'a TreeNode>,
}

/// 菜单 id 前缀，节点 id 按字节编码，任意字符的 id 都不撞车。`<前缀>-label` 给节点文案用。
pub(super) fn menu_id(field_root: &str, node_id: &str) -> String {
    let node: String = node_id.bytes().map(|byte| format!("{byte:02x}")).collect();
    format!("kxed-tree-move-{}-{node}", state_key(field_root, "tree"))
}

/// 结果文字的落点与「移动」菜单，放在节点行尾。
pub(super) fn render(
    labels: &MoveLabels,
    id: &str,
    tabindex: &str,
    around: Around<'_>,
    sink: &mut RenderSink<'_>,
) {
    let trigger_id = format!("{id}-trigger");
    let trigger_name = format!("{trigger_id} {id}-label");
    let livecell_key = format!("menu:{id}");
    let indent = match around.previous {
        None => Err(&labels.no_previous),
        Some(previous) if previous.leaf => Err(&labels.previous_leaf),
        Some(previous) if previous.children.is_none() => Err(&labels.previous_unloaded),
        Some(previous) => Ok((previous.id.as_str(), DropPosition::Inside)),
    };
    let items = [
        (
            &labels.up,
            around
                .previous
                .map(|node| (node.id.as_str(), DropPosition::Before))
                .ok_or(&labels.first),
        ),
        (
            &labels.down,
            around
                .next
                .map(|node| (node.id.as_str(), DropPosition::After))
                .ok_or(&labels.last),
        ),
        (
            &labels.outdent,
            around
                .parent
                .map(|parent| (parent, DropPosition::After))
                .ok_or(&labels.root),
        ),
        (&labels.indent, indent),
    ];
    let state = AttrBag::new().directive("x-data", STATE);
    let transition_attrs = DROPDOWN_TRANSITION
        .iter()
        .fold(AttrBag::new(), |bag, &(name, value)| bag.attr(name, value));
    view! {
        <span
            class="kxed-tree-moved"
            data-kxed-tree-moved=""
            data-moved={&labels.moved}
            data-failed={&labels.failed}
        ></span>
    }
    .render_to(sink);
    view! {
        <div
            class="kxed-menu"
            data-livecell-menu=""
            data-livecell-key={&livecell_key}
            ..&state
            x-on:click.outside="close()"
            x-on:click="select($event)"
            x-on:keydown.escape="escape($event)"
            x-on:keydown.tab="tab($event)"
        >
            <button
                type="button"
                id={&trigger_id}
                class="kxed-button kxed-button-subtle kxed-color-primary kxed-menu-trigger kxed-tree-move"
                data-kxed-size="xs"
                tabindex={tabindex}
                aria-haspopup="menu"
                aria-controls={id}
                aria-labelledby={&trigger_name}
                x-ref={TRIGGER_REF}
                x-bind:aria-expanded="open ? 'true' : 'false'"
                x-on:click="toggle()"
                x-on:keydown.arrow-down.prevent="openAt(false)"
                x-on:keydown.arrow-up.prevent="openAt(true)"
            >{&labels.open}</button>
            <div
                id={id}
                class="kxed-menu-panel"
                data-placement="bottom-end"
                role="menu"
                aria-labelledby={&trigger_id}
                tabindex="-1"
                x-ref={PANEL_REF}
                x-show="open"
                x-cloak=""
                ..&transition_attrs
            >
                {Lazy::new(|s| {
                    for (text, to) in items {
                        item(text, to, s);
                    }
                })}
            </div>
        </div>
    }
    .render_to(sink);
}

/// 走不通的方向禁用，原因写在项里。
fn item(text: &str, to: Result<(&str, DropPosition), &String>, sink: &mut RenderSink<'_>) {
    let target = to.ok().map(|(target, _)| target);
    let position = to.ok().map(|(_, position)| position.as_str());
    let reason = to.err();
    view! {
        <div class="kxed-menu-row" role="none">
            <button
                type="button"
                class="kxed-menu-item"
                role="menuitem"
                tabindex="-1"
                disabled={reason.is_some()}
                data-kxed-tree-target={target}
                data-kxed-tree-position={position}
            >
                <span class="kxed-menu-label">{text}</span>
                @if let Some(reason) = reason {
                    <span class="kxed-tree-move-reason">{reason}</span>
                }
            </button>
        </div>
    }
    .render_to(sink);
}
