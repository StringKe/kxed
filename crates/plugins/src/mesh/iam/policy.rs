//! 声明式四元组权限策略（`QuadPolicy`）：以单一事实源同时驱动 Fly `ResourceAccess` 裁决与 `AppManifest` 权限字典注册。

use crate::mesh::iam::types::{PermissionSpec, ResolvedAccess};

/// 单条四元组策略动作定义：保存动作标识、可读标签与可选说明。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuadAction {
    action: String,
    label: String,
    description: Option<String>,
}

impl QuadAction {
    pub fn action(&self) -> &str {
        &self.action
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

/// 声明式四元组权限策略（`"{app}:{domain}:{resource}:{action}"`）：单一事实源同时驱动
/// Fly `ResourceAccess` 裁决（[`QuadPolicy::access`]）与 `AppManifest` 权限字典生成（[`QuadPolicy::permission_specs`]）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuadPolicy {
    app: String,
    domain: String,
    resource: String,
    resource_label: Option<String>,
    actions: Vec<QuadAction>,
}

impl QuadPolicy {
    /// 创建绑定到 `(app, domain, resource)` 的空四元组策略。
    pub fn new(
        app: impl Into<String>,
        domain: impl Into<String>,
        resource: impl Into<String>,
    ) -> Self {
        Self {
            app: app.into(),
            domain: domain.into(),
            resource: resource.into(),
            resource_label: None,
            actions: Vec::new(),
        }
    }

    /// 设置资源可读名称（如「订单」）；生成 `PermissionSpec` 时自动拼装为 `"{资源名} - {动作标签}"`。
    #[must_use]
    pub fn with_resource_label(mut self, label: impl Into<String>) -> Self {
        let raw = label.into();
        let trimmed = raw.trim();
        self.resource_label = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self
    }

    /// 声明只读动作集：`list`（列表）与 `view`（查看）。
    #[must_use]
    pub fn read_only(self) -> Self {
        self.action("list", "列表").action("view", "查看")
    }

    /// 声明标准增删改查动作集：`list`、`view`、`create`、`update`、`delete`。
    #[must_use]
    pub fn crud(self) -> Self {
        self.read_only()
            .action("create", "新建")
            .action("update", "编辑")
            .action("delete", "删除")
    }

    /// 追加回收站恢复动作：`restore`（恢复）。
    #[must_use]
    pub fn with_restore(self) -> Self {
        self.action("restore", "恢复")
    }

    /// 声明或更新单个动作及其展示标签（保留首次声明顺序；空动作名会被忽略）。
    #[must_use]
    pub fn action(mut self, action: impl Into<String>, label: impl Into<String>) -> Self {
        self.upsert_action(action.into(), label.into(), None);
        self
    }

    /// 声明或更新单个动作，并同时附带展示标签与说明文本。
    #[must_use]
    pub fn action_with_description(
        mut self,
        action: impl Into<String>,
        label: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        let desc = description.into();
        let trimmed = desc.trim();
        let desc = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self.upsert_action(action.into(), label.into(), desc);
        self
    }

    /// 批量覆盖（或补充）各动作的展示标签。
    #[must_use]
    pub fn with_labels<A, L>(mut self, labels: impl IntoIterator<Item = (A, L)>) -> Self
    where
        A: Into<String>,
        L: Into<String>,
    {
        for (action, label) in labels {
            self.upsert_action(action.into(), label.into(), None);
        }
        self
    }

    /// 批量为已声明动作附加说明文本。
    #[must_use]
    pub fn with_descriptions<A, D>(mut self, descriptions: impl IntoIterator<Item = (A, D)>) -> Self
    where
        A: Into<String>,
        D: Into<String>,
    {
        for (action, description) in descriptions {
            let action = action.into();
            let desc = description.into();
            let trimmed = desc.trim();
            if let Some(existing) = self.actions.iter_mut().find(|item| item.action == action) {
                existing.description = (!trimmed.is_empty()).then(|| trimmed.to_owned());
            }
        }
        self
    }

    pub fn app(&self) -> &str {
        &self.app
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }

    pub fn resource(&self) -> &str {
        &self.resource
    }

    pub fn resource_label(&self) -> Option<&str> {
        self.resource_label.as_deref()
    }

    pub fn actions(&self) -> &[QuadAction] {
        &self.actions
    }

    /// 判断动作是否已在本策略中声明。
    pub fn has_action(&self, action: &str) -> bool {
        self.actions.iter().any(|item| item.action == action)
    }

    /// 拼装指定动作的完整四元组权限键 `"{app}:{domain}:{resource}:{action}"`。
    pub fn permission_key(&self, action: &str) -> String {
        format!("{}:{}:{}:{action}", self.app, self.domain, self.resource)
    }

    /// 生成供 `AppManifest::with_permissions` 注册的完整权限字典列表（与声明顺序一致）。
    pub fn permission_specs(&self) -> Vec<PermissionSpec> {
        self.actions
            .iter()
            .map(|entry| {
                let label = match &self.resource_label {
                    Some(resource) => format!("{resource} - {}", entry.label),
                    None => entry.label.clone(),
                };
                let mut spec = PermissionSpec::new(self.permission_key(&entry.action), label);
                if let Some(description) = &entry.description {
                    spec = spec.with_description(description.clone());
                }
                spec
            })
            .collect()
    }

    /// 基于 Hub 解析出的 [`ResolvedAccess`] 判定已声明动作是否放行（超管自动通过，未声明动作一律拒绝）。
    pub fn can_resolved_action(&self, access: &ResolvedAccess, action: &str) -> bool {
        self.has_action(action)
            && (access.is_super_admin
                || access.can_quad(&self.app, &self.domain, &self.resource, action))
    }

    fn upsert_action(&mut self, action: String, label: String, description: Option<String>) {
        let trimmed = action.trim();
        if trimmed.is_empty() {
            return;
        }
        let action = trimmed.to_owned();
        if let Some(existing) = self.actions.iter_mut().find(|item| item.action == action) {
            existing.label = label;
            if description.is_some() {
                existing.description = description;
            }
            return;
        }
        self.actions.push(QuadAction {
            action,
            label,
            description,
        });
    }
}

#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(all(feature = "mesh-iam", feature = "livecell-fly"))))]
impl QuadPolicy {
    /// 按策略声明的标准资源动作集合计算 `viewer` 的 [`kxed_livecell::fly::ResourceAccess`]。
    /// 匿名访问者一律返回 `none()`；已登录访问者仅对已声明的标准动作执行超管或 `can_quad` 判定。
    pub fn access(
        &self,
        viewer: &kxed_livecell::sdui::Viewer,
    ) -> kxed_livecell::fly::ResourceAccess {
        use kxed_livecell::fly::ResourceAccess;

        if !viewer.is_authenticated() {
            return ResourceAccess::none();
        }
        let super_admin = viewer.is_super_admin();
        let mut granted = ResourceAccess::none();
        for entry in &self.actions {
            let Some(op) = resource_operation_for(&entry.action) else {
                continue;
            };
            if super_admin
                || viewer.can_quad(&self.app, &self.domain, &self.resource, &entry.action)
            {
                granted = granted.allow(op);
            }
        }
        granted
    }

    /// 判定 `viewer` 是否可执行本策略已声明的指定动作（含自定义业务动作如 `approve`/`export`）。
    ///
    /// 未在本策略中声明的动作一律返回 `false`，避免运行时权限名与清单字典脱节。
    pub fn can_action(&self, viewer: &kxed_livecell::sdui::Viewer, action: &str) -> bool {
        self.has_action(action)
            && viewer.is_authenticated()
            && (viewer.is_super_admin()
                || viewer.can_quad(&self.app, &self.domain, &self.resource, action))
    }
}

#[cfg(feature = "livecell-fly")]
fn resource_operation_for(action: &str) -> Option<kxed_livecell::fly::ResourceOperation> {
    use kxed_livecell::fly::ResourceOperation;

    match action {
        "list" => Some(ResourceOperation::List),
        "view" => Some(ResourceOperation::View),
        "create" => Some(ResourceOperation::Create),
        "update" => Some(ResourceOperation::Update),
        "delete" => Some(ResourceOperation::Delete),
        "restore" => Some(ResourceOperation::Restore),
        _ => None,
    }
}
