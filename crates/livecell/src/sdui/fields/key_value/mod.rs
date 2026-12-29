//! KeyValue 字段：一张键值表。store 里是 `{key, value, id}` 的对象数组，键列与值列各绑一个 `field:<name>.<index>.<key|value>` 目标。

mod codec;
#[cfg(test)]
mod codec_tests;
mod render;
#[cfg(test)]
mod tests;

use crate::sdui::fields::SelectOption;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, field::Field, field_api::field_builders,
    validation::Rule,
};
use codec::{KeyValueConfig, KeyValueMoneyConfig, dehydrate_key_value, validate_key_value};
use kxed_utils::money::Currency;
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct KeyValueEntry {
    pub(super) key: Closure<String>,
    pub(super) value: Closure<String>,
}

impl KeyValueEntry {
    pub fn new(key: impl IntoClosure<String>, value: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into_closure(),
            value: value.into_closure(),
        }
    }
}

pub struct KeyValue {
    pub(super) field: Field,
    entries: Vec<KeyValueEntry>,
    entries_resolver: Closure<Vec<KeyValueEntry>>,
    key_placeholder: Closure<String>,
    value_placeholder: Closure<String>,
    key_label: Option<Closure<String>>,
    value_label: Option<Closure<String>>,
    add_action: Option<Closure<String>>,
    delete_action: Option<Closure<String>>,
    reorder_action: Option<Closure<String>>,
    add_label: Closure<String>,
    editable_keys: Closure<bool>,
    reorderable: Closure<bool>,
    config: Arc<RwLock<KeyValueConfig>>,
    structured_hooks_installed: bool,
}

impl KeyValue {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: super::collection_field(name, ElementKind::KEY_VALUE),
            entries: Vec::new(),
            entries_resolver: Closure::value(Vec::new()),
            key_placeholder: crate::sdui::i18n::msg("sdui-key-value-key"),
            value_placeholder: crate::sdui::i18n::msg("sdui-key-value-value"),
            key_label: None,
            value_label: None,
            add_action: None,
            delete_action: None,
            reorder_action: None,
            add_label: crate::sdui::i18n::msg("sdui-key-value-add"),
            editable_keys: Closure::value(true),
            reorderable: Closure::value(false),
            config: Arc::new(RwLock::new(KeyValueConfig::default())),
            structured_hooks_installed: false,
        }
    }

    fn ensure_structured_hooks(&mut self) {
        if self.structured_hooks_installed {
            return;
        }
        self.structured_hooks_installed = true;
        let rule_cfg = Arc::clone(&self.config);
        self.field
            .rules
            .push(Rule::custom_with_key("key_value", move |value, ctx| {
                let cfg = rule_cfg.read().expect("key value config lock").clone();
                validate_key_value(ctx, value, &cfg)
            }));
        let dehydrate_cfg = Arc::clone(&self.config);
        self.field.dehydrate.state_using = Some(Closure::new(move |ctx| {
            let cfg = dehydrate_cfg.read().expect("key value config lock").clone();
            dehydrate_key_value(ctx.get(ctx.name()), &cfg)
        }));
    }

    /// 限定键列可选值，渲染为原生 `<select>` 并在提交时校验键在白名单内。
    pub fn key_options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        let options: Vec<SelectOption> = options.into_iter().collect();
        self.config
            .write()
            .expect("key value config lock")
            .key_options = Some(options);
        self.ensure_structured_hooks();
        self
    }

    /// 启用定点数金额值列：输出 `inputmode="decimal"` 与 `tabular-nums`，自动识别币种键小数位并按最小货币单位整数读写。
    pub fn value_money(mut self) -> Self {
        let mut cfg = self.config.write().expect("key value config lock");
        cfg.money.get_or_insert_with(KeyValueMoneyConfig::default);
        drop(cfg);
        self.ensure_structured_hooks();
        self
    }

    /// 设置金额值列的默认小数位（键非已知币种代码时生效，默认 2）。
    pub fn value_money_scale(mut self, scale: u8) -> Self {
        let mut cfg = self.config.write().expect("key value config lock");
        cfg.money
            .get_or_insert_with(KeyValueMoneyConfig::default)
            .scale = scale;
        drop(cfg);
        self.ensure_structured_hooks();
        self
    }

    /// 关闭默认的最小货币单位整数读写，保留主单位定点数字符串（如 `"12.50"`）。
    pub fn without_value_money_minor_units(mut self) -> Self {
        let mut cfg = self.config.write().expect("key value config lock");
        cfg.money
            .get_or_insert_with(KeyValueMoneyConfig::default)
            .minor_units = false;
        drop(cfg);
        self.ensure_structured_hooks();
        self
    }

    /// 以 JSON object 双向读写：渲染时自动展开 `{"k": v}`，提交时归一为 JSON object 并校验键唯一。
    pub fn json_object(mut self) -> Self {
        self.config
            .write()
            .expect("key value config lock")
            .as_object = true;
        self.ensure_structured_hooks();
        self
    }

    /// 以 JSON 对象字符串双向读写：水合时自动解析 `Value::String` JSON 对象，提交时序列化回 JSON 字符串；空值默认序列化为 `"{}"`。
    pub fn json_string(mut self) -> Self {
        self.config
            .write()
            .expect("key value config lock")
            .as_json_string = true;
        self.ensure_structured_hooks();
        self
    }

    /// 配置 `json_string()` 模式下空对象提交时的默认字符串（例如 `"{}"` 或 `""`）。
    pub fn json_string_empty_default(mut self, default: impl Into<String>) -> Self {
        let mut cfg = self.config.write().expect("key value config lock");
        cfg.as_json_string = true;
        cfg.json_string_empty_default = Some(default.into());
        drop(cfg);
        self.ensure_structured_hooks();
        self
    }

    /// 允许保留不在 `key_options` 白名单内的历史未知键，避免老数据在编辑提交时丢失或被校验拦截。
    pub fn preserve_unknown_keys(mut self) -> Self {
        self.config
            .write()
            .expect("key value config lock")
            .preserve_unknown_keys = true;
        self.ensure_structured_hooks();
        self
    }

    /// 禁止同一映射中出现重复的非空键。
    pub fn unique_keys(mut self) -> Self {
        self.config
            .write()
            .expect("key value config lock")
            .unique_keys = true;
        self.ensure_structured_hooks();
        self
    }

    /// 币种金额映射快捷配置：按给定币种生成下拉键、启用定点数金额校验与最小单位转换，并以 JSON object 双向读写。
    pub fn currency_money(self, currencies: impl IntoIterator<Item = Currency>) -> Self {
        let options = currencies.into_iter().map(|currency| {
            let code = currency.code();
            SelectOption::new(code, code)
        });
        self.key_options(options).value_money().json_object()
    }

    pub fn entries(mut self, entries: impl IntoIterator<Item = KeyValueEntry>) -> Self {
        self.entries.extend(entries);
        self
    }

    pub fn entries_with(
        mut self,
        entries: impl Fn(&ClosureCtx<'_>) -> Vec<KeyValueEntry> + Send + Sync + 'static,
    ) -> Self {
        self.entries_resolver = Closure::new(entries);
        self
    }

    closure_builders! {
        key_placeholder(placeholder: String);
        value_placeholder(placeholder: String);
        /// 键列表头。声明任一表头就会渲染整行表头，另一列缺席时留空占位保持列对齐。
        key_label(label: String) => Some;
        value_label(label: String) => Some;
    }

    /// 键输入框只读，值仍可编辑，两列都照常提交。它不是服务端边界：提交面里没有可信原值，浏览器改写或增删的键照样提交，固定键要在 service 里按记录原值复核。
    pub fn without_key_editing(self) -> Self {
        self.without_key_editing_if(true)
    }

    pub fn without_key_editing_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.editable_keys = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    pub fn reorderable(self) -> Self {
        self.reorderable_if(true)
    }

    pub fn reorderable_if(mut self, reorderable: impl IntoClosure<bool>) -> Self {
        self.reorderable = reorderable.into_closure();
        self
    }

    closure_builders! {
        add_action(action: String) => Some;
        delete_action(action: String) => Some;
        reorder_action(action: String) => Some;
        add_label(label: String);
    }

    /// `add_label` 的同义入口，两者写同一个槽位。
    pub fn add_action_label(self, label: impl IntoClosure<String>) -> Self {
        self.add_label(label)
    }

    pub(super) fn declared_entries(&self, ctx: &ClosureCtx<'_>) -> Vec<KeyValueEntry> {
        let mut entries = self.entries.clone();
        entries.extend(self.entries_resolver.get(ctx));
        entries
    }

    fn snapshot_config(&self) -> KeyValueConfig {
        self.config.read().expect("key value config lock").clone()
    }

    pub(super) fn row_plan(&self, ctx: &ClosureCtx<'_>, count: usize) -> RowPlan {
        let cfg = self.snapshot_config();
        let interactive = self.field.is_interactive(ctx);
        let key_placeholder = self.key_placeholder.get(ctx);
        let value_placeholder = self.value_placeholder.get(ctx);
        let key_aria_label = self
            .key_label
            .as_ref()
            .map(|label| label.get(ctx))
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| key_placeholder.clone());
        let value_aria_label = self
            .value_label
            .as_ref()
            .map(|label| label.get(ctx))
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| value_placeholder.clone());
        let key_options = cfg.key_options.map(|options| {
            options
                .iter()
                .map(|opt| {
                    (
                        opt.value.get(ctx),
                        opt.label.get(ctx),
                        opt.disabled.get(ctx),
                    )
                })
                .collect()
        });
        RowPlan {
            count,
            interactive,
            editable_keys: self.editable_keys.get(ctx),
            reorderable: interactive && self.reorderable.get(ctx),
            key_placeholder,
            value_placeholder,
            key_aria_label,
            value_aria_label,
            key_options,
            value_money: cfg.money.is_some(),
        }
    }

    pub(super) fn headings(&self, ctx: &ClosureCtx<'_>) -> Option<(String, String)> {
        let key = self.key_label.as_ref().map(|label| label.get(ctx));
        let value = self.value_label.as_ref().map(|label| label.get(ctx));
        match (key, value) {
            (None, None) => None,
            (key, value) => Some((key.unwrap_or_default(), value.unwrap_or_default())),
        }
    }

    pub(super) fn add_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.add_action, crate::sdui::FIELD_ADD, ctx)
    }

    pub(super) fn delete_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.delete_action, crate::sdui::FIELD_REMOVE, ctx)
    }

    pub(super) fn reorder_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.reorder_action, crate::sdui::FIELD_REORDER, ctx)
    }

    pub(super) fn add_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.add_label.get(ctx)
    }
}

/// 一次渲染里每行的形态。placeholder 与只读判定在这里求值一次，不必逐行重算。
pub(super) struct RowPlan {
    pub count: usize,
    /// 字段禁用或只读时为假：不出新增、删除与排序按钮，输入框随字段带 disabled 或 readonly。
    pub interactive: bool,
    pub editable_keys: bool,
    pub reorderable: bool,
    pub key_placeholder: String,
    pub value_placeholder: String,
    pub key_aria_label: String,
    pub value_aria_label: String,
    pub key_options: Option<Vec<(String, String, bool)>>,
    pub value_money: bool,
}

fn resolve(action: &Option<Closure<String>>, default: &str, ctx: &ClosureCtx<'_>) -> String {
    action
        .as_ref()
        .map_or_else(|| default.to_string(), |action| action.get(ctx))
}

field_builders!(KeyValue);
