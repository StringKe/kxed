use super::access::record_decision_timeout;
use super::{routes, Entry, Panel, Shared, Visibility};
use crate::fly::resource::transfer::{self, PanelGate, ResourceTransfer, TransferRoute};
use crate::fly::resource::ActionKind;
use crate::fly::{
    CreatePage, EditPage, ListPage, ResourceAction, ResourceContract, ResourceOperation,
    ResourceRoutes, ViewPage,
};
use crate::sdui::table::{MemoryRecords, TableState};
use crate::sdui::{
    ComponentBox, LiveError, LivecellRuntime, MountCtx, MountError, ProcedureUsage, RouteSkeleton,
    Viewer,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

/// 列表页跳转占位按 `R::table` 声明的图片列与筛选器出形状，只读列结构，不取数。勾选列由 Bulk 动作带出，不在 `R::table` 里，这里按 `R::actions` 补上，占位与真实表格才同形。
fn list_skeleton<R: ResourceContract>(routes: &ResourceRoutes) -> RouteSkeleton {
    let state = TableState::new(routes.key(), Arc::new(MemoryRecords::new([])));
    let table = R::table(&state);
    if R::actions().iter().any(ResourceAction::is_bulk) {
        return table.selectable().route_skeleton();
    }
    table.route_skeleton()
}

#[derive(Clone, Copy)]
enum PageKind {
    List,
    Create,
    View,
    Edit,
}

impl Panel {
    /// 每次进入页面与每次导航裁决各克隆一份 `resource`，持有的数据库句柄这类状态应是共享句柄。
    pub fn resource<R>(mut self, resource: R) -> Self
    where
        R: ResourceContract + Clone,
    {
        let declared = R::routes();
        let routes = ResourceRoutes::new(routes::join(&self.base, declared.base()))
            .with_id_param(declared.id_param());
        let factory = Arc::new(move || resource.clone());
        let source = factory.clone();
        let searched: Arc<dyn Fn() -> R + Send + Sync> = factory.clone();
        self.shared
            .searchers
            .push(super::search::searcher(searched, routes.clone()));
        let (panel, entry) = (self.shared.id.clone(), routes.index_pattern());
        let visibility: Visibility = Arc::new(move |viewer, limit: Duration| {
            let resource = source();
            let (panel, entry) = (panel.clone(), entry.clone());
            // 一次解析的全部可见性回调在同一时刻构造，期限因此从这一批开始算，整段至多一个期限。
            let deadline = Instant::now() + limit;
            // 只有可重试失败才让整次导航裁决失败；拒绝、找不到与到期只隐藏这一条。
            Box::pin(async move {
                let Ok(decision) = timeout_at(deadline, resource.access(&viewer, None)).await
                else {
                    record_decision_timeout(&panel, &entry, limit);
                    return Ok(false);
                };
                match decision {
                    Ok(access) => Ok(access.allows(ResourceOperation::List)),
                    Err(error) if error.is_retryable() => Err(error.to_string()),
                    Err(_) => Ok(false),
                }
            })
        });
        let mut label = super::Label::new(|page| R::localized_plural_label(page));
        label.icon = R::icon();
        let account = self
            .shared
            .account_links
            .as_ref()
            .map(|links| links.profile.clone());
        self.last_entry_start = Some(self.shared.entries.len());
        for (kind, path) in [
            (PageKind::List, routes.index_pattern()),
            (PageKind::Create, routes.create_pattern()),
            (PageKind::View, routes.view_pattern()),
            (PageKind::Edit, routes.edit_pattern()),
        ] {
            let crumb = matches!(kind, PageKind::Edit).then(|| view_crumb::<R>(routes.clone()));
            let routes = routes.clone();
            let factory = factory.clone();
            let account = account.clone();
            self.shared.entries.push(Entry {
                path,
                label: matches!(kind, PageKind::List).then(|| label.clone()),
                visible: matches!(kind, PageKind::List).then(|| visibility.clone()),
                crumb,
                group: self.group,
                skeleton: matches!(kind, PageKind::List).then(|| list_skeleton::<R>(&routes)),
                cluster: None,
                cluster_root: None,
                has_inner_page: true,
                clear_on_forbidden_event: false,
                badge: None,
                factory: Arc::new(move |ctx, _| {
                    let bound = routes.bind(ctx).ok_or_else(|| {
                        LiveError::not_found("Resource route parameter is missing")
                    })?;
                    let resource = factory();
                    Ok(match kind {
                        PageKind::List => {
                            let list = ListPage::with_routes(resource, bound);
                            ComponentBox::new(match &account {
                                Some(account) => list.account_url(account.clone()),
                                None => list,
                            })
                        }
                        PageKind::Create => {
                            ComponentBox::new(CreatePage::with_routes(resource, bound))
                        }
                        PageKind::View => {
                            let relations = resource.embedded_relations();
                            ComponentBox::new(
                                ViewPage::with_routes(resource, bound).relations(relations),
                            )
                        }
                        PageKind::Edit => ComponentBox::new(EditPage::with_routes(resource, bound)),
                    })
                }),
            });
        }
        self.procedures.collect::<R>();
        let kinds: Vec<ActionKind> = R::actions().iter().map(ResourceAction::kind).collect();
        let (export, import) = (
            kinds.contains(&ActionKind::Export),
            kinds.contains(&ActionKind::Import),
        );
        if export || import {
            let factory: Arc<dyn Fn() -> R + Send + Sync> = factory;
            self.transfers.push(Box::new(move |gate, framer, defaults| {
                let list = routes.index_pattern();
                let handler = ResourceTransfer::new(factory, routes, gate)
                    .with_frame(framer)
                    .with_defaults(defaults);
                TransferRoute::new(list, export, import, Arc::new(handler))
            }));
        }
        self
    }
}

/// Resource 引用的 procedure 名字与用法，以及没有槽位的 Resource；`Panel::register` 时交给 runtime 核对并写一条摘要。
#[derive(Default)]
pub(super) struct ProcedureChecks {
    uses: Vec<(String, &'static str, ProcedureUsage)>,
    problems: Vec<String>,
    unslotted: Vec<String>,
}

impl ProcedureChecks {
    /// 自定义页面按字面量名字用到的 procedure，与 `LivecellRuntime::page` 同一套核对。
    pub(super) fn page<C, F>(&mut self, path: &str, factory: &F)
    where
        C: crate::sdui::LiveComponent,
        F: Fn() -> C,
    {
        let owner = format!("page {path}");
        match crate::sdui::probe_page_uses(path, factory) {
            Ok(uses) => self.uses.extend(
                uses.into_iter()
                    .map(|(name, usage)| (owner.clone(), name, usage)),
            ),
            Err(error) => self.problems.push(error.to_string()),
        }
    }

    /// 收集页面动作上通过 `.run(procedure)` 绑定的 procedure 名称，供面板启动期核对。
    pub(super) fn collect_actions(&mut self, owner: String, actions: &[ResourceAction]) {
        self.uses.extend(
            actions
                .iter()
                .filter_map(ResourceAction::bound_procedure)
                .map(|name| (owner.clone(), name, ProcedureUsage::Action)),
        );
    }

    fn collect<R: ResourceContract>(&mut self) {
        let owner = format!("Resource {}", R::label());
        let mut uses = R::form().procedure_uses();
        uses.extend(
            R::actions()
                .iter()
                .filter_map(ResourceAction::bound_procedure)
                .map(|name| (name, ProcedureUsage::Action)),
        );
        match R::procedures() {
            Some(slots) => uses.extend(slots.uses()),
            None => self.unslotted.push(R::label()),
        }
        self.uses.extend(
            uses.into_iter()
                .map(|(name, usage)| (owner.clone(), name, usage)),
        );
        self.problems
            .extend(crate::fly::resource::unsortable::<R>());
    }

    pub(super) fn register(
        &self,
        panel: &str,
        runtime: &LivecellRuntime,
    ) -> Result<(), MountError> {
        if let Some(problem) = self.problems.first() {
            return Err(MountError::ProcedureMismatch(problem.clone()));
        }
        for (owner, name, usage) in &self.uses {
            runtime.declare_procedure(owner.clone(), name, *usage)?;
        }
        if !self.unslotted.is_empty() {
            tracing::info!(target: "kxed::livecell", panel, resources = ?self.unslotted, "these Fly Resources return no procedures(); their data methods must be written by hand");
        }
        Ok(())
    }
}

/// host 不在收集时没有 `{list}/export` 与 `{list}/import` 路由，页头的导出与导入会落到 404，启动时说出来。
pub(super) fn offer_transfers(
    shared: &Arc<Shared>,
    transfers: Vec<super::PendingTransfer>,
    runtime: &LivecellRuntime,
) {
    for pending in transfers {
        let route = pending(
            gate(shared.clone()),
            super::frame::framer(shared.clone(), runtime.clone()),
            shared.defaults.clone(),
        );
        let list = route.list_pattern().to_owned();
        if !transfer::offer(route) {
            tracing::warn!(target: "kxed::livecell", panel = %shared.id, list, "ExportAction and ImportAction need the Panel registered inside FlyAccountPlugin::with_panels; this Resource has no export or import route");
        }
    }
}

/// 与 Panel 页面同一个准入：路径里的租户必须是 viewer 的租户，再交给 `PanelAccess` 裁决列表地址。
fn gate(shared: Arc<Shared>) -> PanelGate {
    Arc::new(
        move |viewer: Viewer, path: String, params: BTreeMap<String, String>| {
            let shared = shared.clone();
            Box::pin(async move {
                if !tenant_admits(&shared, &viewer, |name| {
                    params.get(name).map(String::as_str)
                }) {
                    return Ok(false);
                }
                shared.access.allows(&shared.id, &viewer, &path).await
            })
        },
    )
}

/// Panel 声明了租户参数时，路径里的租户必须是 viewer 的租户；导出导入与全局搜索都先过这一条。
pub(super) fn tenant_admits<'a>(
    shared: &Shared,
    viewer: &Viewer,
    param: impl Fn(&str) -> Option<&'a str>,
) -> bool {
    match &shared.tenant_parameter {
        Some(name) => matches!(
            (param(name), viewer.tenant()),
            (Some(path), Some(tenant)) if path == tenant
        ),
        None => true,
    }
}

/// 从详情进入的编辑页在面包屑里补上详情一段，地址带着同一个列表 `return_to`。
fn view_crumb<R: ResourceContract>(routes: ResourceRoutes) -> super::Crumb {
    Arc::new(move |ctx: &MountCtx<'_>| {
        let bound = routes.bind(ctx)?;
        let url = crate::fly::resource::view_return(&bound, bound.id_of(ctx)?, ctx.query())?;
        let resource = R::localized_label(ctx).into();
        let label = crate::fly::i18n::text(ctx, "fly-view-heading", &[("resource", resource)]);
        Some((label, url))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly::panel::{Panel, PanelAccess};

    struct AllowAll;

    impl PanelAccess for AllowAll {
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
            Ok(true)
        }
    }

    #[test]
    fn tenant_admits_is_fail_closed_when_tenant_param_and_viewer_tenant_are_both_none() {
        let tenant_panel =
            Panel::new("admin", "/t/{tenant}", Arc::new(AllowAll)).tenant_parameter("tenant");
        let shared = &tenant_panel.shared;
        let anon_viewer = Viewer::anonymous();
        let acme_viewer = Viewer::authenticated("1").with_tenant("acme");
        let beta_viewer = Viewer::authenticated("1").with_tenant("beta");

        assert!(!tenant_admits(shared, &anon_viewer, |_| None));
        assert!(!tenant_admits(shared, &anon_viewer, |_| Some("acme")));
        assert!(!tenant_admits(shared, &acme_viewer, |_| None));
        assert!(!tenant_admits(shared, &beta_viewer, |_| Some("acme")));
        assert!(tenant_admits(shared, &acme_viewer, |_| Some("acme")));

        let non_tenant_panel = Panel::new("admin", "/admin", Arc::new(AllowAll));
        assert!(tenant_admits(
            &non_tenant_panel.shared,
            &anon_viewer,
            |_| None
        ));
    }
}
