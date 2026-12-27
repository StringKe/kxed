use super::error::FlowError;
use super::model::{StepEffect, StepRecord, StepStatus};
use crate::state_machine::BoxFuture;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

/// 步骤失败原因，文本会原样落库，不要放凭据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepFailure {
    pub message: String,
}

impl StepFailure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl<E: std::fmt::Display> From<E> for StepFailure {
    fn from(error: E) -> Self {
        Self::new(error.to_string())
    }
}

/// 步骤成功后落库的输入与输出摘要，保持小体积，大产物放对象存储只记引用。
#[derive(Clone, Debug, PartialEq)]
pub struct StepDone {
    pub input: Value,
    pub output: Value,
}

impl StepDone {
    pub fn new(output: Value) -> Self {
        Self {
            input: Value::Null,
            output,
        }
    }

    /// 记录本步骤实际使用的输入摘要。
    pub fn with_input(mut self, input: Value) -> Self {
        self.input = input;
        self
    }
}

/// 交给步骤处理函数的执行上下文。
#[derive(Clone, Debug)]
pub struct StepCtx {
    pub run_id: String,
    pub step_id: String,
    pub step: String,
    pub target: Option<String>,
    /// 第几次执行，从 1 开始，含续跑与自动重试。
    pub attempt: u32,
    /// 创建运行时传入的输入。
    pub input: Value,
    pub(super) group: Option<String>,
    pub(super) outputs: BTreeMap<String, Value>,
}

impl StepCtx {
    /// 写外部资源时带上的幂等键，同一运行同一步骤的所有尝试保持不变。
    pub fn idempotency_key(&self) -> String {
        format!("{}/{}", self.run_id, self.step_id)
    }

    /// 读取已成功步骤的输出。扇出子步骤优先取同一目标下的同名步骤，再取顶层步骤。
    pub fn output(&self, step: &str) -> Option<&Value> {
        if let (Some(group), Some(target)) = (&self.group, &self.target)
            && let Some(value) = self.outputs.get(&format!("{group}/{target}/{step}"))
        {
            return Some(value);
        }
        self.outputs.get(step)
    }
}

type StepFuture = BoxFuture<'static, Result<StepDone, StepFailure>>;
pub(super) type StepHandler = Arc<dyn Fn(StepCtx) -> StepFuture + Send + Sync>;
pub(super) type DiscoverHandler =
    Arc<dyn Fn(StepCtx) -> BoxFuture<'static, Result<Vec<String>, StepFailure>> + Send + Sync>;

#[derive(Clone)]
pub(super) enum StepKind {
    Plain(StepHandler),
    FanOut {
        discover: DiscoverHandler,
        children: Vec<StepDef>,
    },
}

#[derive(Clone)]
pub(super) struct StepDef {
    pub(super) name: String,
    pub(super) effect: StepEffect,
    pub(super) max_attempts: u32,
    pub(super) kind: StepKind,
}

const DEFAULT_MAX_ATTEMPTS: u32 = 3;

impl StepDef {
    fn plain<F>(name: &str, effect: StepEffect, handler: F) -> Self
    where
        F: Fn(StepCtx) -> StepFuture + Send + Sync + 'static,
    {
        Self {
            name: name.to_owned(),
            effect,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            kind: StepKind::Plain(Arc::new(handler)),
        }
    }

    pub(super) fn effective_effect(&self) -> StepEffect {
        match self.kind {
            StepKind::FanOut { .. } => StepEffect::ReadOnly,
            StepKind::Plain(_) => self.effect,
        }
    }

    pub(super) fn record(&self, id: String, target: Option<String>) -> StepRecord {
        StepRecord {
            id,
            step: self.name.clone(),
            target,
            effect: self.effective_effect(),
            status: StepStatus::Pending,
            attempts: 0,
            budget_used: 0,
            input: Value::Null,
            output: Value::Null,
            error: None,
            started_at_unix_ms: None,
            finished_at_unix_ms: None,
        }
    }
}

/// 一类分步骤流程的不可变定义。
#[derive(Clone)]
pub struct FlowDefinition {
    pub(super) name: String,
    pub(super) steps: Vec<StepDef>,
    pub(super) lease: Duration,
    pub(super) retry_delay: Duration,
}

impl FlowDefinition {
    pub fn builder(name: impl Into<String>) -> FlowBuilder {
        FlowBuilder {
            name: name.into(),
            steps: Vec::new(),
            lease: Duration::from_secs(30),
            retry_delay: Duration::from_secs(1),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn find(&self, name: &str) -> Option<&StepDef> {
        fn walk<'a>(steps: &'a [StepDef], name: &str) -> Option<&'a StepDef> {
            steps.iter().find_map(|step| match &step.kind {
                _ if step.name == name => Some(step),
                StepKind::FanOut { children, .. } => walk(children, name),
                StepKind::Plain(_) => None,
            })
        }
        walk(&self.steps, name)
    }
}

/// [`FlowDefinition`] 的构建器，步骤按声明顺序执行。
pub struct FlowBuilder {
    name: String,
    steps: Vec<StepDef>,
    lease: Duration,
    retry_delay: Duration,
}

/// 扇出步骤里每个目标依次执行的子步骤。
#[derive(Default)]
pub struct ChildSteps {
    steps: Vec<StepDef>,
}

impl ChildSteps {
    /// 追加一个子步骤，同一目标内按追加顺序执行。
    pub fn step<F>(mut self, name: &str, effect: StepEffect, handler: F) -> Self
    where
        F: Fn(StepCtx) -> BoxFuture<'static, Result<StepDone, StepFailure>> + Send + Sync + 'static,
    {
        self.steps.push(StepDef::plain(name, effect, handler));
        self
    }

    /// 修改上一个子步骤的自动重试次数上限，对 `ExternalWrite` 无效。
    pub fn max_attempts(mut self, attempts: u32) -> Self {
        if let Some(last) = self.steps.last_mut() {
            last.max_attempts = attempts.max(1);
        }
        self
    }
}

impl FlowBuilder {
    /// 追加一个顶层步骤。`effect` 为 `ExternalWrite` 时失败后不会自动重试。
    pub fn step<F>(mut self, name: &str, effect: StepEffect, handler: F) -> Self
    where
        F: Fn(StepCtx) -> BoxFuture<'static, Result<StepDone, StepFailure>> + Send + Sync + 'static,
    {
        self.steps.push(StepDef::plain(name, effect, handler));
        self
    }

    /// 修改上一个步骤的自动重试次数上限（总执行次数，默认 3），对 `ExternalWrite` 无效。
    pub fn max_attempts(mut self, attempts: u32) -> Self {
        if let Some(last) = self.steps.last_mut() {
            last.max_attempts = attempts.max(1);
        }
        self
    }

    /// 追加按目标展开的步骤：`discover` 只读地列出目标，每个目标依次执行 `children`。
    pub fn fan_out<D, B>(mut self, name: &str, discover: D, children: B) -> Self
    where
        D: Fn(StepCtx) -> BoxFuture<'static, Result<Vec<String>, StepFailure>>
            + Send
            + Sync
            + 'static,
        B: FnOnce(ChildSteps) -> ChildSteps,
    {
        self.steps.push(StepDef {
            name: name.to_owned(),
            effect: StepEffect::ReadOnly,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            kind: StepKind::FanOut {
                discover: Arc::new(discover),
                children: children(ChildSteps::default()).steps,
            },
        });
        self
    }

    /// 执行者租约时长，默认 30 秒。执行中每隔三分之一租期续租一次。
    pub fn lease(mut self, lease: Duration) -> Self {
        self.lease = lease;
        self
    }

    /// 自动重试之间的等待时间，默认 1 秒。
    pub fn retry_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
    }

    pub fn build(self) -> Result<FlowDefinition, FlowError> {
        let name = self.name.trim();
        if name.is_empty() || name.len() > 100 || name.chars().any(char::is_whitespace) {
            return Err(FlowError::InvalidDefinition(
                "flow name must be 1..=100 bytes without whitespace".to_owned(),
            ));
        }
        if self.steps.is_empty() {
            return Err(FlowError::InvalidDefinition(
                "flow needs at least one step".to_owned(),
            ));
        }
        if self.lease < Duration::from_millis(3) {
            return Err(FlowError::InvalidDefinition(
                "flow lease must be at least 3ms".to_owned(),
            ));
        }
        let mut seen = BTreeSet::new();
        validate_names(&self.steps, &mut seen)?;
        Ok(FlowDefinition {
            name: name.to_owned(),
            steps: self.steps,
            lease: self.lease,
            retry_delay: self.retry_delay,
        })
    }
}

fn validate_names(steps: &[StepDef], seen: &mut BTreeSet<String>) -> Result<(), FlowError> {
    for step in steps {
        if step.name.is_empty() || step.name.contains('/') || step.name.len() > 100 {
            return Err(FlowError::InvalidDefinition(format!(
                "step name `{}` must be 1..=100 bytes without `/`",
                step.name
            )));
        }
        if !seen.insert(step.name.clone()) {
            return Err(FlowError::InvalidDefinition(format!(
                "duplicate step name `{}`",
                step.name
            )));
        }
        if let StepKind::FanOut { children, .. } = &step.kind {
            if children.is_empty() {
                return Err(FlowError::InvalidDefinition(format!(
                    "fan-out step `{}` needs at least one child step",
                    step.name
                )));
            }
            validate_names(children, seen)?;
        }
    }
    Ok(())
}
