use crate::procedure::{procedures, ProcedureDescriptor};
use kxed_core::auth::{ActionSet, AuthzError, RouteAuthDecl};
use std::collections::BTreeMap;

/// Procedure 路由级授权声明注册表：强制每个外部 Procedure 显式绑定 `RouteAuthDecl::Action(...)`
/// 或 `RouteAuthDecl::Public { reason }`，并在启动期做严格校验。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcedureAuthRegistry {
    decls: BTreeMap<String, RouteAuthDecl>,
}

impl ProcedureAuthRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记单条 Procedure 授权声明；同一名称重复且声明冲突时返回错误。
    pub fn declare(
        &mut self,
        procedure_name: impl Into<String>,
        decl: RouteAuthDecl,
    ) -> Result<&mut Self, AuthzError> {
        let name = procedure_name.into();
        if name.trim().is_empty() {
            return Err(AuthzError::InvalidRouteAuthDecl(
                "procedure name must be non-empty".to_owned(),
            ));
        }
        match &decl {
            RouteAuthDecl::Action(id) if id.trim().is_empty() => {
                return Err(AuthzError::InvalidRouteAuthDecl(format!(
                    "procedure `{name}` action id must be non-empty"
                )));
            }
            RouteAuthDecl::Public { reason } if reason.trim().is_empty() => {
                return Err(AuthzError::InvalidRouteAuthDecl(format!(
                    "public procedure `{name}` must provide a non-empty reason"
                )));
            }
            _ => {}
        }
        if let Some(existing) = self.decls.get(&name) {
            if existing != &decl {
                return Err(AuthzError::InvalidRouteAuthDecl(format!(
                    "conflicting RouteAuthDecl registered for procedure `{name}`"
                )));
            }
            return Ok(self);
        }
        self.decls.insert(name, decl);
        Ok(self)
    }

    pub fn declare_action<A: ActionSet>(
        &mut self,
        procedure_name: impl Into<String>,
        action: A,
    ) -> Result<&mut Self, AuthzError> {
        self.declare(procedure_name, RouteAuthDecl::action(action))
    }

    pub fn declare_action_id(
        &mut self,
        procedure_name: impl Into<String>,
        action_id: impl Into<String>,
    ) -> Result<&mut Self, AuthzError> {
        self.declare(procedure_name, RouteAuthDecl::action_id(action_id)?)
    }

    pub fn declare_public(
        &mut self,
        procedure_name: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<&mut Self, AuthzError> {
        self.declare(procedure_name, RouteAuthDecl::public(reason)?)
    }

    pub fn get(&self, procedure_name: &str) -> Option<&RouteAuthDecl> {
        self.decls.get(procedure_name)
    }

    pub fn declarations(&self) -> &BTreeMap<String, RouteAuthDecl> {
        &self.decls
    }

    /// 启动期严格校验：列出所有缺少 `RouteAuthDecl` 或声明与 `descriptor.public` 冲突的外部 Procedure。
    pub fn validate_descriptors<'a>(
        &self,
        descriptors: impl IntoIterator<Item = &'a ProcedureDescriptor>,
    ) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        for descriptor in descriptors {
            if descriptor.internal {
                continue;
            }
            match self.decls.get(descriptor.name) {
                Some(RouteAuthDecl::Action(action)) => {
                    if descriptor.public {
                        errors.push(format!(
                            "procedure `{}` ({}) is marked `public` but bound to Action({action:?}); remove `public` or declare RouteAuthDecl::Public",
                            descriptor.name, descriptor.source
                        ));
                    } else if action.trim().is_empty() {
                        errors.push(format!(
                            "procedure `{}` ({}) has an empty Action id",
                            descriptor.name, descriptor.source
                        ));
                    }
                }
                Some(RouteAuthDecl::Public { reason }) => {
                    if reason.trim().is_empty() {
                        errors.push(format!(
                            "procedure `{}` ({}) is declared Public with an empty reason",
                            descriptor.name, descriptor.source
                        ));
                    }
                }
                None => {
                    errors.push(format!(
                        "procedure `{}` ({}) is missing RouteAuthDecl (must bind Action(...) or Public {{ reason }})",
                        descriptor.name, descriptor.source
                    ));
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// 校验当前全局注册表中的所有可见外部 Procedure。
    pub fn validate_registered(&self) -> Result<(), Vec<String>> {
        self.validate_descriptors(procedures().map(|reg| reg.descriptor))
    }
}
