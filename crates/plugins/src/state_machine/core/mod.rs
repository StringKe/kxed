//! 状态机声明式定义、转移表校验、守卫与回调契约。

mod hooks;

pub use hooks::{
    AfterTransitionEvent, AfterTransitionHook, BoxFuture, FireOptions, GuardCtx, TransitionGuard,
    TransitionOutcome,
};

use crate::state_machine::StateMachineError;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::hash::Hash;
use std::sync::Arc;

/// 状态值与持久化字符串之间的双向映射契约。
pub trait StateKey: Clone + Eq + Hash + Debug + Send + Sync + 'static {
    /// 稳定持久化键名，用于存储、审计与状态图导出。
    fn as_str(&self) -> &str;

    /// 从持久化键名还原状态值。
    fn from_str(raw: &str) -> Option<Self>;
}

/// 事件值到持久化字符串的单向映射契约。
pub trait EventKey: Clone + Eq + Hash + Debug + Send + Sync + 'static {
    /// 稳定事件名，用于转移表匹配与审计记录。
    fn as_str(&self) -> &str;

    /// 从审计记录中的事件名还原事件值。
    fn from_str(raw: &str) -> Option<Self>;
}

impl StateKey for String {
    fn as_str(&self) -> &str {
        self.as_str()
    }

    fn from_str(raw: &str) -> Option<Self> {
        Some(raw.to_owned())
    }
}

impl EventKey for String {
    fn as_str(&self) -> &str {
        self.as_str()
    }

    fn from_str(raw: &str) -> Option<Self> {
        Some(raw.to_owned())
    }
}

/// 单条转移规则定义。
pub struct TransitionRule<S, E, C> {
    pub from: S,
    pub event: E,
    pub to: S,
    pub guard: Option<TransitionGuard<S, E, C>>,
}

impl<S: Clone, E: Clone, C> Clone for TransitionRule<S, E, C> {
    fn clone(&self) -> Self {
        Self {
            from: self.from.clone(),
            event: self.event.clone(),
            to: self.to.clone(),
            guard: self.guard.clone(),
        }
    }
}

type RuleMap<S, E, C> = BTreeMap<(String, String), TransitionRule<S, E, C>>;

/// 不可变的状态机拓扑定义，可在多请求间廉价克隆共享。
pub struct MachineDefinition<S, E, C = serde_json::Value> {
    name: String,
    initial: S,
    rules: Arc<RuleMap<S, E, C>>,
    hooks: Arc<Vec<AfterTransitionHook<S, E, C>>>,
}

impl<S, E, C> Clone for MachineDefinition<S, E, C>
where
    S: Clone,
{
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            initial: self.initial.clone(),
            rules: Arc::clone(&self.rules),
            hooks: Arc::clone(&self.hooks),
        }
    }
}

impl<S, E, C> MachineDefinition<S, E, C>
where
    S: StateKey,
    E: EventKey,
{
    /// 创建状态机构建器。
    pub fn builder(name: impl Into<String>, initial: S) -> MachineBuilder<S, E, C> {
        MachineBuilder {
            name: name.into(),
            initial,
            rules: Vec::new(),
            hooks: Vec::new(),
        }
    }

    /// 状态机唯一名称。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 实例初始状态。
    pub fn initial(&self) -> &S {
        &self.initial
    }

    /// 查找指定 `(from, event)` 对应的转移规则。
    pub fn find_rule(&self, from: &S, event: &E) -> Option<&TransitionRule<S, E, C>> {
        self.rules
            .get(&(from.as_str().to_owned(), event.as_str().to_owned()))
    }

    /// 判断从 `from` 状态是否声明了接受 `event` 的转移规则。
    pub fn can_transition(&self, from: &S, event: &E) -> bool {
        self.find_rule(from, event).is_some()
    }

    /// 列出指定状态下声明允许的所有事件。
    pub fn allowed_events(&self, from: &S) -> Vec<E> {
        let from_key = from.as_str();
        self.rules
            .iter()
            .filter(|((state, _), _)| state == from_key)
            .map(|(_, rule)| rule.event.clone())
            .collect()
    }

    /// 返回所有后置异步回调。
    pub fn after_hooks(&self) -> &[AfterTransitionHook<S, E, C>] {
        &self.hooks
    }

    /// 导出 Mermaid `stateDiagram-v2` 状态图定义。
    pub fn to_mermaid(&self) -> String {
        let mut out = String::from("stateDiagram-v2\n");
        out.push_str(&format!("    [*] --> {}\n", self.initial.as_str()));
        for rule in self.rules.values() {
            out.push_str(&format!(
                "    {} --> {}: {}\n",
                rule.from.as_str(),
                rule.to.as_str(),
                rule.event.as_str()
            ));
        }
        out
    }
}

/// 状态机声明式构建器。
pub struct MachineBuilder<S, E, C = serde_json::Value> {
    name: String,
    initial: S,
    rules: Vec<TransitionRule<S, E, C>>,
    hooks: Vec<AfterTransitionHook<S, E, C>>,
}

impl<S, E, C> MachineBuilder<S, E, C>
where
    S: StateKey,
    E: EventKey,
    C: Send + Sync + 'static,
{
    /// 声明一条无守卫转移规则。
    pub fn transition(mut self, from: S, event: E, to: S) -> Self {
        self.rules.push(TransitionRule {
            from,
            event,
            to,
            guard: None,
        });
        self
    }

    /// 声明一条带同步守卫条件的转移规则。
    pub fn guarded_transition<F>(mut self, from: S, event: E, to: S, guard: F) -> Self
    where
        F: Fn(&GuardCtx<'_, S, E, C>) -> Result<(), String> + Send + Sync + 'static,
    {
        let guard = Arc::new(guard);
        self.rules.push(TransitionRule {
            from,
            event,
            to,
            guard: Some(Arc::new(move |ctx| {
                let result = guard(&ctx);
                Box::pin(async move { result })
            })),
        });
        self
    }

    /// 声明一条带异步守卫条件的转移规则。
    pub fn async_guarded_transition<F>(mut self, from: S, event: E, to: S, guard: F) -> Self
    where
        F: for<'a> Fn(GuardCtx<'a, S, E, C>) -> BoxFuture<'a, Result<(), String>>
            + Send
            + Sync
            + 'static,
    {
        self.rules.push(TransitionRule {
            from,
            event,
            to,
            guard: Some(Arc::new(guard)),
        });
        self
    }

    /// 注册状态成功落盘后执行的异步回调。
    pub fn on_after_transition<F>(mut self, hook: F) -> Self
    where
        F: Fn(AfterTransitionEvent<S, E, C>) -> BoxFuture<'static, Result<(), String>>
            + Send
            + Sync
            + 'static,
    {
        self.hooks.push(Arc::new(hook));
        self
    }

    /// 校验并构造不可变的 [`MachineDefinition`]。
    pub fn build(self) -> Result<MachineDefinition<S, E, C>, StateMachineError> {
        let name = self.name.trim();
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_whitespace) {
            return Err(StateMachineError::InvalidDefinition(
                "machine name must be 1..=128 bytes without whitespace".to_owned(),
            ));
        }
        if self.initial.as_str().is_empty() {
            return Err(StateMachineError::InvalidDefinition(
                "initial state key must not be empty".to_owned(),
            ));
        }
        let mut map = BTreeMap::new();
        let mut seen_states = BTreeSet::new();
        seen_states.insert(self.initial.as_str().to_owned());
        for rule in self.rules {
            let from_key = rule.from.as_str().to_owned();
            let event_key = rule.event.as_str().to_owned();
            let to_key = rule.to.as_str().to_owned();
            if from_key.is_empty() || event_key.is_empty() || to_key.is_empty() {
                return Err(StateMachineError::InvalidDefinition(
                    "state and event keys must not be empty".to_owned(),
                ));
            }
            seen_states.insert(from_key.clone());
            seen_states.insert(to_key);
            let pair = (from_key.clone(), event_key.clone());
            if map.insert(pair, rule).is_some() {
                return Err(StateMachineError::InvalidDefinition(format!(
                    "duplicate transition rule for ({from_key}, {event_key})"
                )));
            }
        }
        Ok(MachineDefinition {
            name: name.to_owned(),
            initial: self.initial,
            rules: Arc::new(map),
            hooks: Arc::new(self.hooks),
        })
    }
}
