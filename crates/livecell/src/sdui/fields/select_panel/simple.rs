//! 表格筛选、分页、工具条与行内编辑共用的轻量自定义单选下拉。
//! 通过 `data-livecell-custom-select` 交由浏览器扩展同步隐藏输入与派发 `input`/`change`，服务端协议与原生 `<select>` 保持一致。

use super::{SELECT_DROPDOWN, SELECT_TRIGGER};
use crate::sdui::directive::Directive;
use crate::sdui::fields::autocomplete::listbox::{ROOT, picker_style, render_combobox_chevron};
use crate::sdui::schema::{ElementKind, Size};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, push_style, view};

pub(crate) struct SimpleOption {
    pub value: String,
    pub label: String,
    pub key: Option<String>,
}

impl SimpleOption {
    pub(crate) fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            key: None,
        }
    }

    pub(crate) fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }
}

pub(crate) struct SimpleSelect {
    pub id: Option<String>,
    pub name: Option<String>,
    pub aria_label: String,
    pub model: Option<String>,
    pub debounce_ms: String,
    pub selected: String,
    pub options: Vec<SimpleOption>,
    pub disabled: bool,
    pub compact: bool,
    pub size: Option<Size>,
    pub trigger_class: Option<&'static str>,
    pub extra_input_attrs: AttrBag,
}

impl SimpleSelect {
    pub(crate) fn new(aria_label: impl Into<String>, selected: impl Into<String>) -> Self {
        Self {
            id: None,
            name: None,
            aria_label: aria_label.into(),
            model: None,
            debounce_ms: "0".to_string(),
            selected: selected.into(),
            options: Vec::new(),
            disabled: false,
            compact: false,
            size: None,
            trigger_class: None,
            extra_input_attrs: AttrBag::new(),
        }
    }

    #[cfg(feature = "fly")]
    pub(crate) fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub(crate) fn model(mut self, target: impl Into<String>) -> Self {
        self.model = Some(target.into());
        self
    }

    pub(crate) fn extra_input_attr(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.extra_input_attrs = self.extra_input_attrs.attr(name, value.into());
        self
    }

    pub(crate) fn debounce_ms(mut self, ms: impl Into<String>) -> Self {
        self.debounce_ms = ms.into();
        self
    }

    pub(crate) fn options(mut self, options: impl IntoIterator<Item = SimpleOption>) -> Self {
        self.options.extend(options);
        self
    }

    pub(crate) fn disabled_if(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub(crate) fn size(mut self, size: Size) -> Self {
        self.size = Some(size);
        self
    }

    pub(crate) fn trigger_class(mut self, class: &'static str) -> Self {
        self.trigger_class = Some(class);
        self
    }

    pub(crate) fn render(self, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_form_widgets(sink);
        let current_label = self
            .options
            .iter()
            .find(|option| option.value == self.selected)
            .or_else(|| self.options.first())
            .map_or(self.selected.as_str(), |option| option.label.as_str());

        let mut hidden = AttrBag::new()
            .attr("type", "hidden")
            .data("kxed-select-input", "")
            .attr("value", &self.selected);
        if let Some(name) = &self.name {
            hidden = hidden.name(name);
        }
        if let Some(model) = &self.model {
            hidden = hidden
                .data("livecell-debounce", &self.debounce_ms)
                .data("livecell-events", "change")
                .data("livecell-model", model);
        }
        if self.disabled {
            hidden = hidden.boolean("disabled", true);
        }
        hidden = hidden.merge(&self.extra_input_attrs);

        // 与表单 Select 触发键同为带 tabindex 的 div combobox，筛选栏与表单里元素一致。
        let mut trigger = AttrBag::new()
            .class(ElementKind::INPUT.default_classes())
            .class(SELECT_TRIGGER.default_classes())
            .role("combobox");
        if let Some(id) = &self.id {
            trigger = trigger.id(id);
        }
        if let Some(class) = self.trigger_class {
            trigger = trigger.class(class);
        }
        trigger = trigger
            .aria("expanded", "false")
            .aria("haspopup", "listbox")
            .aria("label", &self.aria_label)
            .directive("x-bind:aria-controls", "listId()");
        trigger = if self.disabled {
            trigger.aria("disabled", "true").tabindex(-1)
        } else {
            trigger
                .tabindex(0)
                .attr("x-bind:aria-expanded", "open")
                .attr("x-on:click", "toggle()")
                .attr("x-on:keydown.enter.prevent", "toggle()")
                .attr("x-on:keydown.space.prevent", "toggle()")
                .attr("x-on:keydown.arrow-down.prevent", "show()")
        };

        // 同一筛选会在工具条与抽屉里各渲染一份，页面上还可能有几张表，服务端拼不出不重复的 id，由浏览器组件生成。
        // 列表因此带固定的 data-livecell-key，否则局部更新拿客户端 id 当键，对不上服务端那份会整块换掉。
        let list_id = AttrBag::new().directive("x-bind:id", "listId()");
        let dropdown_attrs = AttrBag::new()
            .class(SELECT_DROPDOWN.default_classes())
            .attr("x-show", "open")
            .attr("x-cloak", "");

        let mut root = AttrBag::new()
            .class(ElementKind::SELECT_PANEL.default_classes())
            .class(ROOT.default_classes());
        if self.compact {
            root = root.class("kxed-select-compact");
        }
        if let Some(size) = self.size.and_then(Size::data_value) {
            root = root.data(Size::DATA, size);
        }
        root = root
            .data("livecell-custom-select", "")
            .attr("x-data", "kxedPicker()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr("x-on:click.outside", "close()");

        let option_buttons: Vec<(usize, AttrBag, &str)> = self
            .options
            .iter()
            .enumerate()
            .map(|(idx, option)| {
                let selected = option.value == self.selected;
                let mut button = AttrBag::new()
                    .class(ElementKind::SELECT_OPTION.default_classes())
                    .attr("type", "button")
                    .role("option")
                    .aria("selected", selected.to_string())
                    .data("kxed-label", &option.label)
                    .data("kxed-value", &option.value)
                    .attr("x-on:click", "close()");
                if let Some(key) = &option.key {
                    button = button.data("livecell-key", key);
                }
                if self.disabled {
                    button = button.boolean("disabled", true);
                }
                (idx, button, option.label.as_str())
            })
            .collect();

        sink.render(view! {
            <div ..root>
                <input ..hidden>
                <div ..trigger>
                    <span class="kxed-select-trigger-text" data-kxed-select-label="">{current_label}</span>
                    {Lazy::new(render_combobox_chevron)}
                </div>
                <div ..dropdown_attrs>
                    <div
                        class={ElementKind::SELECT_LIST.default_classes()}
                        role="listbox"
                        aria-label={&self.aria_label}
                        data-livecell-key="listbox"
                        ..list_id
                    >
                        @for (idx, button, label) in &option_buttons key=*idx {
                            <button ..button>{*label}</button>
                        }
                    </div>
                </div>
            </div>
        });
        push_style(sink, picker_style());
        push_style(
            sink,
            crate::sdui::style!(file: "assets/select-dropdown.css"),
        );
    }
}
