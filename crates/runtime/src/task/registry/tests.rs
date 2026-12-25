use super::{NormalRunner, Registration, Registry, TaskRegisterError};
use crate::task::storage::MAX_STORE_DECLARATIONS;
use crate::task::{NormalTask, TaskCtx, TaskMode, TaskSpec};
use serde::{Deserialize, Serialize};
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
struct Last;

impl TaskSpec for Last {
    type Output = ();
    type Error = ();
    const KEY: u64 = 60_000;
    const NAME: &'static str = "test.registry.last";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Last {
    async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Overflow;

impl TaskSpec for Overflow {
    type Output = ();
    type Error = ();
    const KEY: u64 = 60_001;
    const NAME: &'static str = "test.registry.overflow";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Overflow {
    async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Renamed;

impl TaskSpec for Renamed {
    type Output = ();
    type Error = ();
    const KEY: u64 = crate::task::key_of("test.registry.renamed");
    const NAME: &'static str = "test.registry.renamed";
    const ALIASES: &'static [&'static str] = &["test.registry.previous"];
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Renamed {
    async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
        Ok(())
    }
}

/// 领取请求携带全部已注册声明，注册数超过存储请求上限时必须在注册阶段拒绝，而不是让运行期领取失败。
#[test]
fn registration_beyond_the_store_declaration_limit_is_rejected() {
    let registry = Registry::default();
    {
        let mut entries = registry.0.write().unwrap();
        for index in 0..MAX_STORE_DECLARATIONS - 1 {
            let key = 1_000 + index as u64;
            let name: &'static str = Box::leak(format!("test.filler.{key}").into_boxed_str());
            entries.insert(
                key,
                Registration {
                    type_id: TypeId::of::<Last>(),
                    name,
                    primary: name,
                    primary_key: key,
                    version: 1,
                    mode: TaskMode::Normal,
                    max_input_bytes: 64,
                    max_result_bytes: 64,
                    dead_letter: false,
                    failed_hook: false,
                    rate: None,
                    global_concurrency: None,
                    runner: Arc::new(NormalRunner::<Last>(PhantomData)),
                },
            );
        }
    }
    registry.register_normal::<Last>().unwrap();
    assert_eq!(
        registry.stored_declarations(None).len(),
        MAX_STORE_DECLARATIONS
    );
    assert_eq!(
        registry.register_normal::<Overflow>(),
        Err(TaskRegisterError::TooManyDeclarations { key: Overflow::KEY })
    );
    assert!(registry.runner::<Overflow>().is_none());
}

/// `routes` 重路由的声明及其全部别名一并归入目标队列通道，未重路由声明保持原队列。
#[test]
fn routes_move_a_declaration_and_its_aliases_into_the_target_queue() {
    let routes =
        std::collections::BTreeMap::from([(Renamed::NAME.to_owned(), "reports".to_owned())]);
    let registry = Registry::routed(&routes);
    registry.register_normal::<Renamed>().unwrap();
    registry.register_normal::<Last>().unwrap();
    let mut routed: Vec<_> = registry
        .queue_declarations("reports")
        .into_iter()
        .map(|stored| stored.name)
        .collect();
    routed.sort();
    assert_eq!(routed, ["test.registry.previous", "test.registry.renamed"]);
    let default: Vec<_> = registry
        .queue_declarations(crate::task::DEFAULT_TASK_QUEUE)
        .into_iter()
        .map(|stored| stored.name)
        .collect();
    assert_eq!(default, [Last::NAME]);
    let runner = registry.runner::<Renamed>().unwrap();
    assert_eq!(runner.queue(), Some("reports"));
    assert_eq!(runner.name(), Renamed::NAME);
}

/// 按别名及其派生键写入的记录可通过别名条目领取，并在执行与 Cron 解析时映射到主声明。
#[test]
fn an_alias_is_claimable_under_its_alias_key_and_resolves_to_the_primary() {
    let registry = Registry::default();
    registry.register_normal::<Renamed>().unwrap();
    let declared = registry.stored_declarations(None);
    let alias_key = crate::task::key_of("test.registry.previous");
    assert!(
        declared
            .iter()
            .any(|stored| stored.kind == alias_key && stored.name == "test.registry.previous")
    );
    let target = registry
        .cron_target(alias_key, "test.registry.previous", 1)
        .expect("alias resolves");
    assert_eq!(target.name, "test.registry.renamed");
    assert_eq!(target.kind, Renamed::KEY);
    assert!(
        registry
            .normal_runner_for(alias_key, "test.registry.previous", 1, 8, 64)
            .is_ok()
    );
}
