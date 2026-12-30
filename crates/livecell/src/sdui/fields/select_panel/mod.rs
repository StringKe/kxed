//! Select 的自定义浮层与搜索面板。选项渲染成按钮而不是原生 `<option>`，支持分组、描述、HTML 与本地过滤，提交值由 hidden input 承载。

mod options;
mod search_trigger;
pub(crate) mod simple;
mod trigger;

use self::options::render_options;
use self::search_trigger::{inline_search, render_search_trigger};
use self::trigger::render_trigger;
use super::autocomplete::listbox::{OPEN_SCOPE, ROOT, combobox, list_id, picker_style};
use super::select::{Select, SelectOption};
use crate::sdui::directive::Directive;
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent, nested::register_rendered};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{AttrBag, AttrBagExt, EmptyState, Lazy, RenderSink, push_style, view};
use serde_json::Value;

/// combobox 渲染所需的已求值状态，从 `Select::render_with_context` 里对 closure 求值后传入，与 `field`（静态配置）和 `ctx`（求值上下文）职责分开。
pub(super) struct ComboboxState<'a> {
    pub name: &'a str,
    pub control: AttrBag,
    /// listbox 的可访问名称。它是 div 而不是 labelable 控件，`<label for>` 管不到。
    pub list_name: AttrBag,
    /// 可聚焦触发器上的必填、出错与说明关联。
    pub trigger_state: AttrBag,
    pub search_label: String,
    pub placeholder: String,
    pub selected_values: &'a [String],
    pub configured_options: &'a [SelectOption],
    /// 已选但不在当前这一页远程结果里的条目，不进列表，只在触发器上显示名称。
    pub unlisted_options: &'a [SelectOption],
    pub searchable: bool,
    pub clearable: bool,
    pub remote_search: bool,
    pub has_more: bool,
    pub search_value: &'a str,
    pub multiple: bool,
    pub wrap_labels: bool,
    pub option_html: bool,
    pub disabled: bool,
    pub readonly: bool,
    /// 字段既不禁用也不只读；为假时选项按钮一律禁用，否则只读的面板照样能点选。
    pub interactive: bool,
}

impl ComboboxState<'_> {
    /// 触发器上能显示名称的条目。
    fn named_options(&self) -> impl Iterator<Item = &SelectOption> {
        self.configured_options.iter().chain(self.unlisted_options)
    }
}

pub(super) fn render_combobox(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: ComboboxState<'_>,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_form_widgets(sink);
    if field.field.visible.get(ctx) {
        if state.multiple {
            register_toggled(ctx, &state);
        }
        if state.interactive {
            ctx.offer_local_choice(&field.field, state.name, &state.control);
        }
    }
    let mut list_attrs = AttrBag::new()
        .id(list_id(state.name))
        .class(ElementKind::SELECT_LIST.default_classes())
        .role("listbox")
        .merge(&state.list_name);
    if state.multiple {
        list_attrs = list_attrs.aria("multiselectable", "true");
    }
    if state.searchable {
        // 焦点留在搜索框：点选项不抢焦点，可滚动的列表也不占 Tab 停靠点。
        list_attrs = list_attrs.tabindex(-1).attr("x-on:mousedown.prevent", "");
    }
    // 多选值以逗号拼接进 hidden input；随动作提交与恢复期回放时浏览器按 array 形状拆分，不加标记会把 "a,b" 当成单个字符串写回 store。
    let mut hidden_control = state
        .control
        .clone()
        .id(state.name)
        .attr("type", "hidden")
        .name(state.name)
        .attr("value", state.selected_values.join(","));
    if state.multiple {
        hidden_control = hidden_control.data("livecell-value", "array");
    }
    let mut panel_attrs = AttrBag::new()
        .class(ElementKind::SELECT_PANEL.default_classes())
        .class(ROOT.default_classes())
        .data("kxed-placeholder", &state.placeholder)
        // 搜索词不写进 x-data：属性值一变 Alpine 就重建组件，打开中的浮层随之收起。组件从搜索框的 value 读初值。
        .directive("x-data", OPEN_SCOPE);
    if state.multiple {
        panel_attrs = panel_attrs.boolean("data-kxed-select-multiple", true);
    }
    let panel_attrs = panel_attrs
        .attr("x-on:keydown.escape", "escape($event)")
        .attr("x-on:click.outside", "close()");
    let dropdown_attrs = AttrBag::new()
        .class(SELECT_DROPDOWN.default_classes())
        .attr("x-show", "open")
        .attr("x-cloak", "");
    let has_options = !state.configured_options.is_empty();
    // 远程搜索的结果随服务端更新念条数；没有选项时由下面的提示念。
    if state.remote_search && has_options {
        list_attrs = list_attrs.data("kxed-results", "");
    }
    let local_empty = (has_options && state.searchable && !state.remote_search)
        .then(|| ctx.sdui("sdui-no-matching-options"));
    let no_options = !has_options && !state.has_more && !field.loading.get(ctx);
    let empty_options_msg = no_options
        .then(|| field.empty_options_message.as_ref().map(|msg| msg.get(ctx)))
        .flatten()
        .filter(|msg| !msg.is_empty());
    let loading_msg = field
        .loading
        .get(ctx)
        .then(|| field.loading_message.get(ctx));
    let state_ref = &state;
    // 收起时只占一个输入框高，点开后在浮层里搜索或勾选，避免撑破表单布局。
    sink.render(view! {
        <div ..panel_attrs>
            <input ..hidden_control>
            @if inline_search(state_ref) {
                {Lazy::new(|s| render_search_trigger(field, ctx, state_ref, s))}
            } else {
                {Lazy::new(|s| render_trigger(field, ctx, state_ref, s))}
            }
            <div ..dropdown_attrs>
                @if state_ref.searchable && !inline_search(state_ref) {
                    {Lazy::new(|s| render_search_input(field, ctx, state_ref, s))}
                }
                <div ..list_attrs>
                    {Lazy::new(|s| render_options(ctx, state_ref, s))}
                    // 焦点留在搜索框时方向键只在列表里走，「加载更多」作为末项才够得着。
                    @if state_ref.has_more && state_ref.searchable {
                        {Lazy::new(|s| render_load_more_button(field, ctx, state_ref, s))}
                    }
                </div>
                {local_empty.as_ref().map(|msg| view! {
                    <p
                        class={format!("{} kxed-select-empty", ElementKind::SELECT_STATUS.default_classes())}
                        x-show="noMatch()"
                        x-cloak=""
                    >
                        {msg}
                    </p>
                })}
                @if no_options {
                    @if let Some(ref msg) = empty_options_msg {
                        <p class={format!("{} kxed-select-empty", ElementKind::SELECT_STATUS.default_classes())} data-kxed-say="">
                            {msg}
                        </p>
                    } else {
                        <div class="kxed-select-empty" data-kxed-say="">
                            {Lazy::new(|s| EmptyState::make().simple().render_schema(ctx, s))}
                        </div>
                    }
                }
                {loading_msg.as_deref().map(|msg| view! {
                    <p class={ElementKind::SELECT_STATUS.default_classes()} data-kxed-say="">{msg}</p>
                })}
                @if state_ref.has_more && !state_ref.searchable {
                    {Lazy::new(|s| render_load_more_button(field, ctx, state_ref, s))}
                }
            </div>
        </div>
    });
    push_style(sink, picker_style());
    push_style(
        sink,
        crate::sdui::style!(file: "assets/select-dropdown.css"),
    );
}

pub(crate) const SELECT_DROPDOWN: ElementKind = ElementKind::new("kxed-select-dropdown");
pub(crate) const SELECT_TRIGGER: ElementKind = ElementKind::new("kxed-select-trigger");

/// `$field.toggle` 在 store 缺值时按渲染登记建立数组：合并视图里有数组时按视图，没有取值时按展示出来的声明值，否则一次切换会丢掉页面上已选的默认项。
fn register_toggled(ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) {
    let collection = match ctx.peek(state.name) {
        Some(Value::Array(_)) => RenderedCollection::View,
        None | Some(Value::Null) if !state.selected_values.is_empty() => {
            let items = state
                .selected_values
                .iter()
                .map(|value| Value::from(value.as_str()));
            RenderedCollection::Declared(items.collect())
        }
        _ => return,
    };
    register_rendered(ctx, state.name, collection);
}

fn render_search_input(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: &ComboboxState<'_>,
    sink: &mut RenderSink<'_>,
) {
    let search = search_attrs(field, ctx, state)
        .attr("type", "search")
        .attr("placeholder", field.search_placeholder.get(ctx))
        .aria("label", &state.search_label)
        // 往回离开时先把焦点交还触发器，下一步才落到触发器之前；往后离开由失焦收起。
        .attr("x-on:keydown.shift.tab", "close()");
    sink.render(view! { <input ..search> });
}

/// 搜索框的 combobox 接线与绑定：焦点始终留在它上面，本地过滤读 Alpine 的 `search`，远程搜索再把词经 livecell model 回传。浮层里的搜索框与可搜索单选的触发输入框共用。
fn search_attrs(field: &Select, ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) -> AttrBag {
    let list_id = list_id(state.name);
    let search = AttrBag::new().class(ElementKind::OPTIONS_SEARCH.default_classes());
    let mut search = combobox(search, &list_id)
        // 局部更新后靠 id 恢复这个输入框上的当前项。
        .id(format!("{list_id}-input"))
        .aria("autocomplete", "list")
        .attr("value", state.search_value)
        .attr("x-model", "search");
    if state.remote_search {
        let target = field
            .search_target
            .as_ref()
            .map(|target| target.get(ctx))
            .unwrap_or_else(|| format!("field:{}:search", ctx.item_path(state.name)));
        search = search
            .data("livecell-model", target)
            .data("livecell-events", "input")
            .data(
                "livecell-debounce",
                field.field.debounce.get(ctx).as_millis().to_string(),
            );
    }
    search
}

fn render_load_more_button(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: &ComboboxState<'_>,
    sink: &mut RenderSink<'_>,
) {
    let action = field
        .load_more_action
        .as_ref()
        .map(|action| action.get(ctx))
        .unwrap_or_else(|| crate::sdui::FIELD_LOAD_MORE.to_string());
    let name = if action.starts_with("$field.") {
        ctx.item_path(state.name)
    } else {
        state.name.to_string()
    };
    let params = serde_json::to_string(&[name.as_str(), state.search_value])
        .expect("select load more params serialize");
    let label = field.load_more_label.get(ctx);
    let mut button = AttrBag::new()
        .class(ElementKind::SELECT_MORE.default_classes())
        .attr("type", "button")
        .data("livecell-click", action)
        .data("livecell-params", params);
    if state.searchable {
        button = button
            .id(format!("{}-more", list_id(state.name)))
            .role("option")
            .tabindex(-1);
    }
    sink.render(view! { <button ..button>{&label}</button> });
}

#[cfg(test)]
mod tests {
    use crate::sdui::fields::select::{Select, SelectOption};

    #[test]
    fn multiple_searchable_select_renders_as_dropdown_not_inline_list() {
        let html = Select::make("tags")
            .label("标签")
            .multiple()
            .searchable()
            .search_value("du")
            .options([
                SelectOption::new("a", "选项 A"),
                SelectOption::new("b", "选项 B"),
            ])
            .render_to_string();

        assert!(
            html.contains("kxed-select-trigger"),
            "multiple+searchable Select must render combobox trigger: {html}"
        );
        assert!(
            html.contains("kxed-select-dropdown"),
            "multiple+searchable Select must render floating dropdown: {html}"
        );
        assert!(
            html.contains("x-data=\"kxedPicker()\"") && html.contains("value=\"du\""),
            "搜索词走搜索框的 value，x-data 不随它变化: {html}"
        );
        assert!(
            html.contains("kxed-options-search") && html.contains("aria-multiselectable=\"true\""),
            "dropdown must keep search input and multiselectable listbox: {html}"
        );
    }
}
