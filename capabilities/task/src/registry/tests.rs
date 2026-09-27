use super::{NormalRunner, Registration, Registry, TaskRegistrationError};
use crate::storage::MAX_STORE_DECLARATIONS;
use crate::{NormalTask, TaskContext, TaskFuture, TaskMode, TaskSpec};
use serde::{Deserialize, Serialize};
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
struct Last;

impl TaskSpec for Last {
    type Output = ();
    type Error = ();
    const KIND: u16 = 60_000;
    const IDENTITY: &'static str = "test.registry.last";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Last {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<(), ()>> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Serialize, Deserialize)]
struct Overflow;

impl TaskSpec for Overflow {
    type Output = ();
    type Error = ();
    const KIND: u16 = 60_001;
    const IDENTITY: &'static str = "test.registry.overflow";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Overflow {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<(), ()>> {
        Box::pin(async { Ok(()) })
    }
}

/// 领取请求携带全部已注册声明，注册数超过存储请求上限时必须在注册阶段拒绝，而不是让运行期领取失败。
#[test]
fn registration_beyond_the_store_declaration_limit_is_rejected() {
    let registry = Registry::default();
    {
        let mut entries = registry.0.write().unwrap();
        for kind in 0..MAX_STORE_DECLARATIONS - 1 {
            let kind = 1_000 + kind as u16;
            let identity: &'static str = Box::leak(format!("test.filler.{kind}").into_boxed_str());
            entries.insert(
                kind,
                Registration {
                    type_id: TypeId::of::<Last>(),
                    identity,
                    version: 1,
                    mode: TaskMode::Normal,
                    max_input_bytes: 64,
                    max_result_bytes: 64,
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
        Err(TaskRegistrationError::TooManyDeclarations {
            kind: Overflow::KIND
        })
    );
    assert!(registry.runner::<Overflow>().is_none());
}
