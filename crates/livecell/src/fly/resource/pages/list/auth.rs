use super::ListPage;
use crate::fly::resource::access::{authorize, authorize_bounded, settle_row};
use crate::fly::resource::procedures as slots;
use crate::fly::resource::{
    ActionKind, ResourceAccess, ResourceContract, ResourceError, ResourceOperation,
};
use crate::sdui::table::MemoryRecords;
use crate::sdui::{cell_text, ProcedureRunner, Viewer};
use futures_util::FutureExt;
use std::collections::BTreeMap;
use std::sync::Arc;

impl<R: ResourceContract> ListPage<R> {
    pub(super) fn reject(&mut self, error: ResourceError) {
        self.access = ResourceAccess::none();
        self.row_access.clear();
        self.actions.clear();
        self.table.set_source(Arc::new(MemoryRecords::new([])));
        self.header_widgets.clear();
        self.filter_options.clear();
        self.revealed_secret = None;
        self.error = Some(error);
    }

    /// 可重试失败原样交回调用方，不固定拒绝态；终局失败才清空页面。
    pub(super) async fn authorize_list(&mut self, viewer: &Viewer) -> Result<bool, ResourceError> {
        if self.error.is_some() {
            return Ok(false);
        }
        match authorize(
            self.resource.as_ref(),
            viewer,
            None,
            ResourceOperation::List,
        )
        .await
        .and_then(|access| match self.trash {
            true => access.require(ResourceOperation::Restore),
            false => Ok(access),
        }) {
            Ok(access) => {
                self.access = access;
                Ok(true)
            }
            Err(error) if error.is_retryable() => Err(error),
            Err(error) => {
                self.reject(error);
                Ok(false)
            }
        }
    }

    pub(super) async fn authorize_rows(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
    ) -> Result<(), ResourceError> {
        authorize_loaded_rows(
            self.resource.as_ref(),
            &self.table,
            &mut self.actions,
            &mut self.row_access,
            &self.access,
            self.trash,
            viewer,
            runner,
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn authorize_loaded_rows<R: ResourceContract>(
    resource: &R,
    table: &crate::sdui::table::TableState,
    actions: &mut crate::fly::resource::actions::ActionState,
    row_access_out: &mut BTreeMap<String, ResourceAccess>,
    access: &ResourceAccess,
    trash: bool,
    viewer: &Viewer,
    runner: Option<&dyn ProcedureRunner>,
) -> Result<(), ResourceError> {
    // 取数失败由表格自己呈现：永久失败（如无效游标）已清空快照，页面保持可操作以便改查询；
    // 拒权只由 authorize_list 判定。主键解析不了的行是数据缺陷，重试不会变好：只收回该行的权限与动作。
    let loaded = table.loaded_records();
    let mut missing_key_sample: Option<Vec<String>> = None;
    let rows: Vec<(String, R::Id)> = loaded
        .into_iter()
        .filter_map(|row| {
            let key = cell_text(row.value().get(R::key_field()));
            if key.is_empty() {
                if missing_key_sample.is_none() {
                    missing_key_sample = Some(
                        row.value()
                            .as_object()
                            .map(|map| map.keys().cloned().collect())
                            .unwrap_or_default(),
                    );
                }
                return None;
            }
            key.parse::<R::Id>().ok().map(|id| (key, id))
        })
        .collect();
    if let Some(available_fields) = missing_key_sample {
        tracing::warn!(
            target: "kxed::livecell",
            resource = %R::label(),
            key_field = R::key_field(),
            ?available_fields,
            "Fly list record is missing key_field; row links and row actions will be hidden for affected rows"
        );
    }
    let page = slots::prefetch::<R>(rows.iter().map(|(key, _)| key.clone()).collect()).await?;
    let grants = slots::with_prefetch(page, async {
        authorize_bounded(rows.iter().map(|(_, id)| {
            FutureExt::map(resource.access(viewer, Some(id)), |decision| {
                settle_row(decision, ResourceAccess::none())
            })
        }))
        .await
    })
    .await?;
    let row_access: BTreeMap<String, ResourceAccess> =
        rows.into_iter().map(|(key, _)| key).zip(grants).collect();
    if trash {
        actions.clear();
    } else {
        actions
            .refresh_rows(resource, viewer, runner, row_access.keys().cloned())
            .await?;
        if !resource.supports_create() || !access.allows(ResourceOperation::Create) {
            actions.withhold(ActionKind::Import);
        }
    }
    *row_access_out = row_access;
    Ok(())
}
