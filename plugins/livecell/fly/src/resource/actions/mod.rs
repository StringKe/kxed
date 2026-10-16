mod execute;
mod header;
mod presentation;
mod state;

pub(crate) use header::PageHeader;
pub(crate) use presentation::RowDelete;
pub(crate) use state::ActionState;

use kxed_livecell_sdui::{Action, Color, Dehydrator, IntoSchema, Schema, SchemaSource, Validator};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionScope {
    Page,
    Record,
    Bulk,
}

/// 目标由页面核对记录范围后构造；service 不从 modal 字段或 metadata 取记录身份。
#[derive(Clone, Debug)]
pub enum ActionTarget<I> {
    Page,
    Record(I),
    Bulk(Vec<I>),
}

#[derive(Clone)]
pub struct ResourceAction {
    name: String,
    scope: ActionScope,
    action: Action,
    validator: Option<Validator>,
    dehydrator: Option<Dehydrator>,
}

impl ResourceAction {
    pub fn new(name: impl Into<String>, scope: ActionScope) -> Self {
        let name = name.into();
        assert!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "resource action name must be a nonempty identifier"
        );
        // 一个按钮区最多一个主按钮，它属于页面的主入口；动作缺省是 default variant，要强调时在 `configure` 里改色。
        Self {
            action: Action::make(format!("$resource.action.{name}")).color(Color::Default),
            name,
            scope,
            validator: None,
            dehydrator: None,
        }
    }

    /// 外观复用 SDUI，事件目标、参数与 modal key 由 Fly 绑定。
    pub fn configure(mut self, configure: impl FnOnce(Action) -> Action) -> Self {
        let method = self.method();
        self.action = configure(self.action).action(method);
        self
    }

    /// 不设时按 modal 表单派生，没有 modal 时不校验任何字段。
    pub fn validator(mut self, validator: Validator) -> Self {
        self.validator = Some(validator);
        self
    }

    /// 不设时按 modal 表单派生，没有 modal 时提交面是空对象。
    pub fn dehydrator(mut self, dehydrator: Dehydrator) -> Self {
        self.dehydrator = Some(dehydrator);
        self
    }

    pub(crate) fn submit_validator(&self) -> Validator {
        self.validator
            .clone()
            .unwrap_or_else(|| Validator::from_schema(self.modal_form()))
    }

    pub(crate) fn submit_dehydrator(&self) -> Dehydrator {
        self.dehydrator
            .clone()
            .unwrap_or_else(|| Dehydrator::from_schema(self.modal_form()))
    }

    fn modal_form(&self) -> SchemaSource {
        self.action
            .modal_form()
            .unwrap_or_else(|| Schema::new().into_schema())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn scope(&self) -> ActionScope {
        self.scope
    }

    pub fn method(&self) -> String {
        format!("$resource.action.{}", self.name)
    }

    /// 行级 key 带规范化后的记录身份，两个同名 modal 不会共用输入。
    pub fn key(&self, record: Option<&str>) -> String {
        match record {
            Some(record) => format!("{}:{record}", self.method()),
            None => self.method(),
        }
    }
}
