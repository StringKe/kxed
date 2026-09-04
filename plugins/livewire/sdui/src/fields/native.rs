use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlDiv, HtmlInput, HtmlProgress, HtmlSpan, ToHtml};

fn native_picker(
    field: &Field,
    input_type: &'static str,
    value: &Closure<String>,
    extra_class: Option<&'static str>,
    context: &ClosureCtx<'_>,
) -> Html {
    let (prepared, value) = field.bind(value, context);
    let mut input = HtmlInput::new()
        .with_attributes(prepared.control_attributes())
        .id(&prepared.name)
        .r#type(input_type)
        .name(&prepared.name)
        .value(&value);
    if let Some(extra_class) = extra_class {
        input = input.class(extra_class);
    }
    prepared.wrap(input.to_html(), FieldChrome::Input, None)
}

pub struct DatePicker {
    pub(super) field: Field,
    value: Closure<String>,
}

impl DatePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            value: Closure::value(String::new()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        native_picker(&self.field, "date", &self.value, None, context)
    }
}

field_builders!(DatePicker);

pub struct DateTimePicker {
    pub(super) field: Field,
    value: Closure<String>,
}

impl DateTimePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            value: Closure::value(String::new()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        native_picker(&self.field, "datetime-local", &self.value, None, context)
    }
}

field_builders!(DateTimePicker);

pub struct TimePicker {
    pub(super) field: Field,
    value: Closure<String>,
}

impl TimePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            value: Closure::value(String::new()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        native_picker(&self.field, "time", &self.value, None, context)
    }
}

field_builders!(TimePicker);

pub struct ColorPicker {
    pub(super) field: Field,
    value: Closure<String>,
}

impl ColorPicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::COLOR_INPUT),
            value: Closure::value(String::new()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        native_picker(
            &self.field,
            "color",
            &self.value,
            Some(ElementKind::COLOR_INPUT.default_classes()),
            context,
        )
    }
}

field_builders!(ColorPicker);

pub struct FileUpload {
    pub(super) field: Field,
    accept: Option<Closure<String>>,
    multiple: Closure<bool>,
}

impl FileUpload {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            accept: None,
            multiple: Closure::value(false),
        }
    }

    pub fn accept(mut self, accept: impl IntoClosure<String>) -> Self {
        self.accept = Some(accept.into_closure());
        self
    }

    pub fn multiple(self) -> Self {
        self.multiple_if(true)
    }

    pub fn multiple_if(mut self, multiple: impl IntoClosure<bool>) -> Self {
        self.multiple = multiple.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let ctx = prepared.ctx();
        let mut input = HtmlInput::new()
            .with_attributes(
                prepared
                    .control_attributes()
                    .without("data-livewire-model")
                    .without("data-livewire-events")
                    .without("data-livewire-debounce")
                    // file input 的 value 是文件名，没有恢复价值；descriptor 已进 store。
                    .without("data-livewire-restore")
                    .data("livewire-upload", format!("field:{}", prepared.name)),
            )
            .id(&prepared.name)
            .r#type("file")
            .name(&prepared.name);
        if let Some(accept) = &self.accept {
            input = input.attr("accept", accept.get(&ctx));
        }
        if self.multiple.get(&ctx) {
            input = input.multiple();
        }
        let status = file_upload_status(&format!("field:{}", prepared.name));
        prepared.wrap(
            Html::fragment([input.to_html(), status]),
            FieldChrome::Input,
            None,
        )
    }
}

field_builders!(FileUpload);

fn file_upload_status(target: &str) -> Html {
    let target_json = serde_json::to_string(target).expect("upload target serializes");
    HtmlDiv::new()
        .class("kxed-upload-progress")
        .attr("x-data", "{uploading:false,failed:false,progress:0}")
        .attr("x-show", "uploading || failed")
        .attr("x-cloak", "")
        .attr("x-bind:data-failed", "failed")
        .attr("x-on:kxed:upload-started.dot.window", format!("if ($event.detail.field === {target_json}) {{ uploading=true; failed=false; progress=0 }}"))
        .attr("x-on:kxed:upload-progress.dot.window", format!("if ($event.detail.field === {target_json}) progress=$event.detail.percent"))
        .attr("x-on:kxed:upload-completed.dot.window", format!("if ($event.detail.field === {target_json}) {{ progress=100; uploading=false; failed=false }}"))
        .attr("x-on:kxed:upload-failed.dot.window", format!("if ($event.detail.field === {target_json}) {{ uploading=false; failed=true }}"))
        .role("status")
        .child(HtmlProgress::new().max("100").attr("x-show", "uploading").attr("x-bind:value", "progress"))
        .child(HtmlSpan::new().attr("x-show", "uploading").attr("x-text", "progress + '%'"))
        .child(HtmlSpan::new().class("kxed-upload-error").attr("x-show", "failed").role("alert").child(Html::text("Upload failed")))
        .to_html()
}
