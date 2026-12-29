//! 脱敏密码/密钥输入组件：新建态作为密码框收集密钥；编辑态检测到已有密文/标记时显示脱敏占位
//! （不把明文或密文回显进 HTML `value`），用户留空或未改动提交时 `dehydrate` 归一为 `Value::Null`，
//! 可直接配合 `fly::FormData::opt_secret` 及 `kxed::crypto::encrypt_secret` / `AppKeyRing`。

use super::text_input::{REVEAL_SCOPE, reveal_button};
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome, FieldConstraint},
    field_api::field_builders,
};
use crate::sdui::{AttrBagExt, RenderSink, RenderSsr, view};
use serde_json::Value;

/// 标记编辑态「该记录已配置密钥」的标准哨兵字符串。
/// 业务在编辑页 `record_value` / `mount_form` 中写入它即可触发脱敏占位，不暴露密文或明文。
pub const SECRET_EXISTING_SENTINEL: &str = "__kxed_secret_existing__";

/// 默认脱敏掩码串，若误提交也会在 `dehydrate` 与 `FormData::opt_secret` 中按「保持不变」跳过。
pub const SECRET_MASK_PLACEHOLDER: &str = "••••••••";

pub struct SecretInput {
    pub(super) field: Field,
    has_existing: Option<Closure<bool>>,
    existing_placeholder: Option<Closure<String>>,
    revealable: Closure<bool>,
    autocomplete: Closure<String>,
    minlength: Option<Closure<usize>>,
    maxlength: Option<Closure<usize>>,
}

impl SecretInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TEXT_INPUT);
        field.sensitive = true;
        field.wrapper_data = Closure::value(REVEAL_SCOPE.to_string());
        field.dehydrate.state_using = Some(Closure::new(dehydrate_secret));
        Self {
            field,
            has_existing: None,
            existing_placeholder: None,
            revealable: Closure::value(true),
            autocomplete: Closure::value("new-password".to_string()),
            minlength: None,
            maxlength: None,
        }
    }

    /// 返回用于编辑页标记「已有已保存密钥」的标准哨兵值，配合 `dehydrate` 与 `FormData::opt_secret` 自动识别为保持不变。
    pub fn existing_sentinel() -> Value {
        Value::String(SECRET_EXISTING_SENTINEL.to_string())
    }

    /// 显式声明当前记录已保存密钥；按条件判定时使用 [`Self::has_existing_if`]。
    /// 未设置时自动根据当前表单状态中同名字段是否非空（非空字符串、哨兵或 `true`）判定。
    pub fn has_existing(self) -> Self {
        self.has_existing_if(true)
    }

    /// 按闭包条件判定当前记录是否已保存密钥（例如读取辅助字段 `has_api_key`）。
    pub fn has_existing_if(mut self, existing: impl IntoClosure<bool>) -> Self {
        self.has_existing = Some(existing.into_closure());
        self
    }

    /// 自定义编辑态已有密钥时的脱敏占位文案；未设置时使用内置多语言文案「••••••••（已配置，留空保持不变）」。
    pub fn existing_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.existing_placeholder = Some(placeholder.into_closure());
        self
    }

    /// 明文显示/隐藏切换按钮默认开启，`revealable_if(false)` 关掉。
    pub fn revealable(self) -> Self {
        self.revealable_if(true)
    }

    pub fn revealable_if(mut self, enabled: impl IntoClosure<bool>) -> Self {
        self.revealable = enabled.into_closure();
        self
    }

    pub fn autocomplete(mut self, autocomplete: impl IntoClosure<String>) -> Self {
        self.autocomplete = autocomplete.into_closure();
        self
    }

    pub fn min_length(mut self, minlength: impl IntoClosure<usize>) -> Self {
        let minlength = minlength.into_closure();
        self.field
            .set_constraint(FieldConstraint::MinLength(minlength.clone()));
        self.minlength = Some(minlength);
        self
    }

    pub fn max_length(mut self, maxlength: impl IntoClosure<usize>) -> Self {
        let maxlength = maxlength.into_closure();
        self.field
            .set_constraint(FieldConstraint::MaxLength(maxlength.clone()));
        self.maxlength = Some(maxlength);
        self
    }

    fn detect_existing(&self, name: &str, ctx: &ClosureCtx<'_>) -> bool {
        if let Some(check) = &self.has_existing {
            return check.get(ctx);
        }
        match ctx.get(name) {
            Some(Value::String(text)) => !text.trim().is_empty(),
            Some(Value::Bool(true)) => true,
            _ => false,
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let probe = self.field.prepare(ctx);
        let existing = self.detect_existing(&probe.name, &probe.ctx());
        let mut prepared = if existing {
            let mut field = self.field.clone();
            field.placeholder = Some(
                self.existing_placeholder
                    .clone()
                    .unwrap_or_else(|| crate::sdui::i18n::msg("sdui-secret-existing-placeholder")),
            );
            // 编辑态已有已保存密钥时允许留空保持不变，HTML 控件不强制 required 阻塞提交。
            field.required = Closure::value(false);
            field.prepare(ctx)
        } else {
            probe
        };
        let ctx = prepared.ctx();
        let mut input = prepared
            .control_attributes()
            .id(&prepared.name)
            .attr("type", "password")
            .name(&prepared.name)
            // 安全不变量：不把已有密文或明文回显进 HTML value 属性。
            .attr("value", "")
            .attr("autocomplete", self.autocomplete.get(&ctx));
        if existing {
            input = input.data("kxed-secret-existing", "true");
        }
        if let Some(minlength) = &self.minlength {
            input = input.attr("minlength", minlength.get(&ctx).to_string());
        }
        if let Some(maxlength) = &self.maxlength {
            input = input.attr("maxlength", maxlength.get(&ctx).to_string());
        }
        if self.revealable.get(&ctx) {
            input = input.attr(":type", "reveal ? 'text' : 'password'");
            if !prepared.field().is_disabled(&ctx) && ctx.lock().is_none() {
                let button = reveal_button(&prepared);
                prepared.set_suffix_if_absent(Closure::value(button));
            }
        }
        let control = view! { <input ..input> };
        prepared.wrap_control(
            FieldChrome::Input,
            |s| {
                crate::sdui::bundles::push_sdui_components(s);
                control.render_to(s);
            },
            sink,
        );
    }
}

/// 判断提交值是否为「留空/未修改」：空串、纯空白、哨兵或掩码一律归一为 `Value::Null`。
fn dehydrate_secret(ctx: &ClosureCtx<'_>) -> Value {
    let raw = ctx.state().unwrap_or_default();
    if raw.trim().is_empty()
        || raw == SECRET_EXISTING_SENTINEL
        || raw == SECRET_MASK_PLACEHOLDER
        || matches!(
            ctx.get(ctx.name()),
            None | Some(Value::Null) | Some(Value::Bool(_))
        )
    {
        Value::Null
    } else {
        Value::String(raw.to_string())
    }
}

field_builders!(SecretInput);
