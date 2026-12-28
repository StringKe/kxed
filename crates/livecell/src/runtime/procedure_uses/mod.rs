//! 页面注册时按字面量名字声明的 procedure 用法。名字在描述文件里才有，写错或 kind 不对要在启动时失败，不能等到用户点到按钮才报错：runner 装入前的声明先挂起，装入时一并核对，之后的声明当场核对。

mod record;

use super::LivecellRuntime;
use crate::{MountError, ProcedureKind, ProcedureRunner};
pub use record::{is_recording_procedure_uses, probe_page_uses, record_procedure_use};

/// 一个名字在页面里的用途，决定它必须是哪种 procedure。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProcedureUsage {
    /// `Schema::bind` 的表单提交。
    Form,
    /// `Action::run`、`ResourceAction::run` 或 Resource 的 `actions` 槽。
    Action,
    /// 写入槽：create、update、delete、restore。
    Write,
    /// 列表、回收站与顶栏搜索槽，或 `ctx.records` 的数据源。
    List,
    /// 按 `id` 取一条记录。
    Find,
    /// 字段的 `remote(query)` 远程选项。
    Options,
}

impl ProcedureUsage {
    fn kind(self) -> ProcedureKind {
        match self {
            Self::Form | Self::Action | Self::Write => ProcedureKind::Mutation,
            Self::List | Self::Find | Self::Options => ProcedureKind::Query,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ProcedureUse {
    owner: String,
    name: &'static str,
    usage: ProcedureUsage,
}

impl ProcedureUse {
    fn check(&self, runner: &dyn ProcedureRunner) -> Result<(), MountError> {
        let mismatch = |problem: String| {
            MountError::ProcedureMismatch(format!(
                "{} uses procedure `{}` as {:?}, but {problem}",
                self.owner, self.name, self.usage
            ))
        };
        let Some(info) = runner.describe(self.name) else {
            return Err(mismatch("no procedure has this name".into()));
        };
        if info.kind != self.usage.kind() {
            return Err(mismatch(format!(
                "it is a {:?}, not a {:?}",
                info.kind,
                self.usage.kind()
            )));
        }
        if info.stream {
            return Err(mismatch("it streams; this use takes a single value".into()));
        }
        Ok(())
    }
}

impl LivecellRuntime {
    /// `owner` 写进错误文案，指出是哪个页面或 Resource。runner 已装入时当场核对，否则等 [`Self::check_procedures`]。
    pub fn declare_procedure(
        &self,
        owner: impl Into<String>,
        name: &'static str,
        usage: ProcedureUsage,
    ) -> Result<(), MountError> {
        let declared = ProcedureUse {
            owner: owner.into(),
            name,
            usage,
        };
        match self.procedure_runner() {
            Some(runner) => declared.check(runner.as_ref()),
            None => {
                self.inner
                    .procedure_uses
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(declared);
                Ok(())
            }
        }
    }

    /// 宿主装入 runner 之后调用一次，核对此前挂起的全部声明；没有 runner 时是 `Ok`，声明继续挂起。
    pub fn check_procedures(&self) -> Result<(), MountError> {
        let Some(runner) = self.procedure_runner() else {
            return Ok(());
        };
        let pending = std::mem::take(
            &mut *self
                .inner
                .procedure_uses
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        pending
            .iter()
            .try_for_each(|declared| declared.check(runner.as_ref()))
    }
}

#[cfg(test)]
mod tests;
