//! TOTP 启用流程的页面 Schema：展示密钥与 otpauth URI，收一次验证码确认，再展示恢复码并要求用户确认已保存。二维码由使用者渲染，组件不引入二维码库。

use super::{
    code_field, FIELD_RECOVERY_ACKNOWLEDGED, FIELD_TOTP_CODE, FIELD_TOTP_SECRET, FIELD_TOTP_URI,
};
use crate::sdui::account::auth::render_submit;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, Rule, Schema, Validator};
use crate::sdui::{
    render_to_string, Action, Checkbox, Placeholder, PreEscaped, RenderSink, RenderSsr, TextInput,
};

/// TOTP 启用表单。密钥与 URI 只读展示且不进提交面：服务端已经持有它们，让它们从浏览器回来等于开放一个由客户端指定密钥的写入口。
pub struct TotpSetupForm {
    secret: Closure<String>,
    uri: Closure<String>,
    qr: Option<Closure<PreEscaped<String>>>,
    recovery_codes: Vec<String>,
    secret_label: Closure<String>,
    uri_label: Closure<String>,
    code_label: Closure<String>,
    recovery_label: Closure<String>,
    acknowledge_label: Closure<String>,
    submit: Option<Action>,
}

impl TotpSetupForm {
    pub fn make(secret: impl IntoClosure<String>, uri: impl IntoClosure<String>) -> Self {
        Self {
            secret: secret.into_closure(),
            uri: uri.into_closure(),
            qr: None,
            recovery_codes: Vec::new(),
            secret_label: crate::sdui::i18n::msg("sdui-totp-secret"),
            uri_label: crate::sdui::i18n::msg("sdui-totp-uri"),
            code_label: crate::sdui::i18n::msg("sdui-authentication-code"),
            recovery_label: crate::sdui::i18n::msg("sdui-totp-recovery-codes"),
            acknowledge_label: crate::sdui::i18n::msg("sdui-totp-acknowledge"),
            submit: None,
        }
    }

    /// 已渲染好的二维码。内容由使用者给出，通常是一段 SVG 或一张 data URI 图片。
    pub fn qr(mut self, qr: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.qr = Some(qr.into_closure());
        self
    }

    /// 一次性恢复码。给了恢复码才会渲染确认勾选框，勾选是启用的必要条件。
    pub fn recovery_codes<C>(mut self, codes: impl IntoIterator<Item = C>) -> Self
    where
        C: Into<String>,
    {
        self.recovery_codes
            .extend(codes.into_iter().map(Into::into));
        self
    }

    pub fn secret_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.secret_label = label.into_closure();
        self
    }

    pub fn uri_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.uri_label = label.into_closure();
        self
    }

    pub fn code_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.code_label = label.into_closure();
        self
    }

    pub fn recovery_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.recovery_label = label.into_closure();
        self
    }

    pub fn acknowledge_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.acknowledge_label = label.into_closure();
        self
    }

    pub fn submit(mut self, submit: Action) -> Self {
        self.submit = Some(submit);
        self
    }

    pub fn secret_field(&self) -> TextInput {
        display_field(FIELD_TOTP_SECRET, &self.secret_label, &self.secret)
    }

    pub fn uri_field(&self) -> TextInput {
        display_field(FIELD_TOTP_URI, &self.uri_label, &self.uri)
    }

    pub fn code_field(&self) -> TextInput {
        code_field(FIELD_TOTP_CODE, self.code_label.clone()).rule(Rule::required())
    }

    /// 恢复码确认框。没有恢复码时返回 `None`，勾选一个空清单没有意义。
    pub fn acknowledge_field(&self) -> Option<Checkbox> {
        (!self.recovery_codes.is_empty()).then(|| {
            Checkbox::make(FIELD_RECOVERY_ACKNOWLEDGED)
                .label(self.acknowledge_label.clone())
                .rule(Rule::accepted())
        })
    }

    pub fn schema(&self) -> Schema {
        let mut schema = Schema::new();
        if let Some(qr) = &self.qr {
            schema = schema.component(QrSlot { qr: qr.clone() });
        }
        schema = schema
            .component(self.secret_field())
            .component(self.uri_field())
            .component(self.code_field());
        if let Some(codes) = self.recovery_list() {
            schema = schema.component(codes);
        }
        match self.acknowledge_field() {
            Some(field) => schema.component(field),
            None => schema,
        }
    }

    pub fn validator(&self) -> Validator {
        let validator = Validator::new().field(&self.code_field());
        match self.acknowledge_field() {
            Some(field) => validator.field(&field),
            None => validator,
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.schema().render(ctx, sink);
        render_submit(self.submit.as_ref(), ctx, sink);
    }

    fn recovery_list(&self) -> Option<Placeholder> {
        if self.recovery_codes.is_empty() {
            return None;
        }
        let list = render_to_string(|sink| {
            sink.buf.push_static("<ul class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::RECOVERY_CODES.default_classes());
            sink.buf.push_static("\">");
            for code in &self.recovery_codes {
                sink.buf.push_static("<li class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::RECOVERY_CODE.default_classes());
                sink.buf.push_static("\">");
                sink.buf.push_escaped(code);
                sink.buf.push_static("</li>");
            }
            sink.buf.push_static("</ul>");
        });
        Some(
            Placeholder::make("recovery_codes")
                .label(self.recovery_label.clone())
                .content_html(PreEscaped(list)),
        )
    }
}

/// 密钥与 URI 都是只读展示：可复制、不进提交面，也不参与校验。
fn display_field(name: &str, label: &Closure<String>, value: &Closure<String>) -> TextInput {
    TextInput::make(name.to_string())
        .label(label.clone())
        .value(value.clone())
        .readonly()
        .copyable()
        .saved(false)
        .extra_input_attribute("spellcheck", "false")
}

struct QrSlot {
    qr: Closure<PreEscaped<String>>,
}

impl crate::sdui::SchemaComponent for QrSlot {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TOTP_QR.default_classes());
        sink.buf.push_static("\">");
        self.qr.get(ctx).render_to(sink);
        sink.buf.push_static("</div>");
    }
}
