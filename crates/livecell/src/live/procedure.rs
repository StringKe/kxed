//! 组件按名字调用 procedure 的出口。engine 不依赖 kxed-core，所以这里只有纯 JSON 的 [`ProcedureRunner`]，由宿主实现并在启动时经 `LivecellRuntime::set_procedure_runner` 装入；身份一律取本页 viewer，组件不能传入别的 viewer。

use super::{ComponentFuture, LiveError, LiveResult, Viewer};
use serde_json::Value;
use std::any::Any;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProcedureKind {
    Query,
    Mutation,
    Subscription,
}

/// 组件构造调用时需要的声明：kind、是否流式、是否按 `id` 绑定记录。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProcedureInfo {
    pub kind: ProcedureKind,
    pub stream: bool,
    pub bound: bool,
}

impl ProcedureInfo {
    pub fn new(kind: ProcedureKind, stream: bool, bound: bool) -> Self {
        Self {
            kind,
            stream,
            bound,
        }
    }
}

/// Fly Resource 写操作成功后交给宿主写入操作审计日志的载荷。
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceMutation {
    pub entity: String,
    pub operation: String,
    pub subject_ids: Vec<String>,
    pub payload: Value,
}

impl ResourceMutation {
    pub fn new(
        entity: impl Into<String>,
        operation: impl Into<String>,
        subject_ids: impl IntoIterator<Item = String>,
        payload: Value,
    ) -> Self {
        Self {
            entity: entity.into(),
            operation: operation.into(),
            subject_ids: subject_ids.into_iter().collect(),
            payload,
        }
    }
}

/// 宿主的实现：`call` 走完整流水线；`admit_many` 只判身份、授权、记录绑定与 `can`，`keys` 为空时判一次；
/// `validate` 只判身份、授权与 input 校验。失败统一是 `LiveError`，字段错误在 `fields` 里。
pub trait ProcedureRunner: Send + Sync + 'static {
    fn call<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>>;

    fn admit_many<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>>;

    fn validate<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult>;

    fn describe(&self, name: &str) -> Option<ProcedureInfo>;

    /// 打开流式 procedure，`StreamSpec::procedure` 经它启动；不提供流的 runner 返回 `Unavailable`。
    fn stream<'a>(
        &'a self,
        _viewer: &'a Viewer,
        name: &'a str,
        _input: Value,
    ) -> ComponentFuture<'a, LiveResult<super::LiveStream>> {
        Box::pin(async move {
            Err(LiveError::unavailable(format!(
                "this ProcedureRunner cannot open the stream `{name}`"
            )))
        })
    }

    /// 用户的一次提交在进入应用写方法之前被拒绝（授权不过、目标不在本页记录集里）时调用一次，宿主据此留下审计；
    /// 渲染时判断按钮可见性的放行检查不走这里。缺省不留痕。
    fn denied<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _submit: super::DeniedSubmit,
    ) -> ComponentFuture<'a, ()> {
        Box::pin(async {})
    }

    /// 用户提交在 Fly 执行闸门（越权、表单校验、版本冲突）被拦下时的统一扩展钩子；缺省不处理。
    fn submit_rejected<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _rejection: super::SubmitRejection,
    ) -> ComponentFuture<'a, ()> {
        Box::pin(async {})
    }

    /// Fly Resource 写操作成功后触发的自动审计钩子；缺省不落库。
    fn resource_mutated<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _mutation: ResourceMutation,
    ) -> ComponentFuture<'a, ()> {
        Box::pin(async {})
    }

    /// 宿主的类型化扩展据此取回自己的实现。
    fn as_any(&self) -> &dyn Any;
}

/// 绑定本页 viewer 的调用句柄，由 `MountCtx`、`EventCtx` 与 `QueryCtx` 的 `procedures()` 给出。
#[derive(Clone, Copy)]
pub struct Procedures<'a> {
    runner: &'a Arc<dyn ProcedureRunner>,
    viewer: &'a Viewer,
}

impl<'a> Procedures<'a> {
    pub(crate) fn new(runner: &'a Arc<dyn ProcedureRunner>, viewer: &'a Viewer) -> Self {
        Self { runner, viewer }
    }

    pub fn viewer(&self) -> &'a Viewer {
        self.viewer
    }

    pub fn runner(&self) -> &'a dyn ProcedureRunner {
        self.runner.as_ref()
    }

    /// 交给活过本次回调的数据源（如表格的 `RecordSource`）：持有 runner 与本页 viewer 的副本。
    pub fn owned(self) -> OwnedProcedures {
        OwnedProcedures {
            runner: self.runner.clone(),
            viewer: self.viewer.clone(),
        }
    }

    pub async fn call(&self, name: impl Into<&'static str>, input: Value) -> LiveResult<Value> {
        self.runner.call(self.viewer, name.into(), input).await
    }

    pub async fn admit_many(
        &self,
        name: impl Into<&'static str>,
        keys: Vec<Value>,
    ) -> LiveResult<Vec<bool>> {
        self.runner.admit_many(self.viewer, name.into(), keys).await
    }

    /// 没有绑定记录的 procedure 只看 role 与 permission。
    pub async fn admit(&self, name: impl Into<&'static str>) -> LiveResult<bool> {
        let decided = self
            .runner
            .admit_many(self.viewer, name.into(), Vec::new())
            .await?;
        Ok(decided.first().copied().unwrap_or(false))
    }

    pub async fn validate(&self, name: impl Into<&'static str>, input: Value) -> LiveResult {
        self.runner.validate(self.viewer, name.into(), input).await
    }

    pub fn describe(&self, name: impl Into<&'static str>) -> Option<ProcedureInfo> {
        self.runner.describe(name.into())
    }
}

/// [`Procedures`] 的自有版本，身份固定为取得它时的本页 viewer。
#[derive(Clone)]
pub struct OwnedProcedures {
    runner: Arc<dyn ProcedureRunner>,
    viewer: Viewer,
}

impl OwnedProcedures {
    pub fn procedures(&self) -> Procedures<'_> {
        Procedures::new(&self.runner, &self.viewer)
    }

    /// 按本页 viewer 把一次被拒的提交交给宿主留痕。
    pub async fn denied(&self, submit: super::DeniedSubmit) {
        self.runner.denied(&self.viewer, submit).await;
    }

    /// 按本页 viewer 把一次在执行闸门被拦下的提交交给宿主扩展钩子。
    pub async fn submit_rejected(&self, rejection: super::SubmitRejection) {
        self.runner.submit_rejected(&self.viewer, rejection).await;
    }

    /// 按本页 viewer 把一次成功的 Fly Resource 写操作交给宿主记入审计日志。
    pub async fn resource_mutated(&self, mutation: ResourceMutation) {
        self.runner.resource_mutated(&self.viewer, mutation).await;
    }
}

tokio::task_local! {
    static CURRENT: Option<OwnedProcedures>;
}

/// 组件回调（mount、event、query、info）期间本页的句柄。签名里没有 ctx 的代码据此调用，如 Fly Resource 走 procedure 槽位的缺省数据方法；
/// `MountCtx::load_async` 登记的 future 沿用登记时的句柄；回调之外与回调里 spawn 出去的任务取不到。
pub fn current_procedures() -> Option<OwnedProcedures> {
    CURRENT.try_with(Clone::clone).ok().flatten()
}

/// 让 `future` 换到别的任务里推进时仍取得到此刻的句柄。
pub(crate) fn carry<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    CURRENT.scope(current_procedures(), future)
}

pub(crate) async fn within<F: std::future::Future>(
    runner: Option<Arc<dyn ProcedureRunner>>,
    viewer: &Viewer,
    future: F,
) -> F::Output {
    let owned = runner.map(|runner| OwnedProcedures {
        runner,
        viewer: viewer.clone(),
    });
    CURRENT.scope(owned, future).await
}

pub(crate) fn procedures<'a>(
    runner: Option<&'a Arc<dyn ProcedureRunner>>,
    viewer: &'a Viewer,
) -> LiveResult<Procedures<'a>> {
    runner
        .map(|runner| Procedures::new(runner, viewer))
        .ok_or_else(|| {
            LiveError::unavailable(
                "no ProcedureRunner is installed; LivecellPlugin installs it when it starts",
            )
        })
}
