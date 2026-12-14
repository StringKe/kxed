/// 用户区与租户切换器要显示的资料。宿主在 mount 里取数后经 `MountCtx::set_viewer_profile` 交给组件。它只决定显示什么，不能代替会话与权限检查。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerProfile {
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub roles: Vec<String>,
    /// 顶栏切换器要列的成员租户，宿主可以只给出一部分（Fly 给当前租户与另外至多 `MENU_TENANT_LIMIT + 1` 个）；
    /// 全部成员租户由账户 service 给出，不从这里读。
    pub menu_tenants: Vec<ViewerTenant>,
}

impl ViewerProfile {
    pub fn is_empty(&self) -> bool {
        self.display_name.is_none()
            && self.avatar_url.is_none()
            && self.roles.is_empty()
            && self.menu_tenants.is_empty()
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.roles.iter().any(|owned| owned == role)
    }

    pub fn current_tenant(&self) -> Option<&ViewerTenant> {
        self.menu_tenants.iter().find(|tenant| tenant.current)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerTenant {
    pub id: String,
    pub name: String,
    pub current: bool,
}

impl ViewerTenant {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            current: false,
        }
    }

    pub fn with_current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }
}
