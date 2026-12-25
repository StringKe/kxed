use super::GraphExecution;
use crate::task::codec::{PayloadError, encode_bounded, encode_payload};
use crate::task::entry::{StoredOutcome, StoredResult};
use crate::task::graph::MapperExecution;
use crate::task::metrics::{GraphPhase as MetricPhase, PanicStage};
use crate::task::registry::GraphScope;
use crate::task::runtime::Execution;
use crate::task::storage::{
    GraphDefinition, GraphMapCheckpoint, GraphPhase, StoredGraph, TaskStoreError,
};
use crate::task::{TaskMode, TaskStatus};
use kxed_core::{CaughtPanic, catch_handler_panic, catch_handler_panic_sync};
use std::sync::Arc;

pub(super) type Outcome = (TaskStatus, StoredOutcome);

impl GraphExecution {
    pub(super) async fn execute(self: Arc<Self>) -> Result<Outcome, TaskStoreError> {
        let prepare = self.shared.metrics.graph_phase(MetricPhase::Prepare);
        let definition = self.new_definition()?;
        let Some(mut graph) = self
            .request(|| {
                self.lease
                    .store
                    .open_graph(self.lease.token, definition.clone())
            })
            .await?
        else {
            self.lease.revoke();
            return Err(TaskStoreError::Unavailable);
        };
        self.definition
            .set(graph.definition.clone())
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        match self.reserve_memory(&graph)? {
            Reservation::Held => {}
            Reservation::Busy => {
                // 放回后 dispatcher 会立即重领，隔一个轮询间隔再放，本机容纳不下的图才不会与领取形成忙循环。
                self.hold_unless_draining(self.shared.settings.storage_poll_interval())
                    .await;
                return Err(TaskStoreError::Unavailable);
            }
            Reservation::Exceeds(bytes) => {
                // 本机配置永远容纳不下，持有一个租约期再放回，给预算更大的进程接手，不与本机领取反复开写事务。
                self.memory
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .take();
                tracing::warn!(
                    task_id = %self.lease.token.id,
                    required_bytes = bytes,
                    map_total_bytes = self.shared.settings.map_total_bytes,
                    "durable graph root needs more coordinator memory than map_total_bytes allows; released after one lease duration"
                );
                self.hold_unless_draining(self.shared.settings.storage_lease_duration)
                    .await;
                return Err(TaskStoreError::Unavailable);
            }
        }
        drop(prepare);
        self.shared
            .metrics
            .record_start(self.envelope.mode, &self.envelope.origin);
        if graph.phase == GraphPhase::Mapping {
            if let Some(outcome) = self.map().await? {
                return Ok(outcome);
            }
            graph.emitted = self.emission.lock().await.emitted;
        }
        let mut hints = super::completion::ChildHints::subscribe(&self, graph.emitted);
        let children = self.shared.metrics.graph_phase(MetricPhase::Children);
        loop {
            let Some(progress) = self
                .request(|| self.lease.store.graph_progress(self.lease.token))
                .await?
            else {
                self.lease.revoke();
                return Err(TaskStoreError::Unavailable);
            };
            graph = progress.graph;
            let remaining = graph
                .emitted
                .checked_sub(progress.terminal_children)
                .ok_or_else(|| self.fail(TaskStoreError::CorruptRecord))?;
            if remaining == 0 {
                break;
            }
            // drain 启动后本进程停止领取子任务，立即交还 root 由活跃节点继续等待协调。
            let interval = self.shared.settings.storage_poll_interval();
            let wait = async {
                match &mut hints {
                    Some(hints) => hints.wait(remaining, interval).await,
                    None => tokio::time::sleep(interval).await,
                }
            };
            tokio::select! {
                biased;
                () = self.shared.drain_started.cancelled() => return Err(TaskStoreError::Unavailable),
                () = wait => {},
            }
        }
        drop(hints);
        drop(children);
        if self.envelope.mode == TaskMode::Map {
            let _phase = self.shared.metrics.graph_phase(MetricPhase::Reduce);
            let report = self.report().await?;
            if report.accepted != graph.emitted {
                return Err(TaskStoreError::CorruptRecord);
            }
            return Ok(if report.has_all_succeeded() {
                match encode_payload(&report, self.envelope.result_limit) {
                    Ok(bytes) => (TaskStatus::Succeeded, StoredOutcome::Succeeded(bytes)),
                    Err(_) => self.failed(StoredOutcome::FailedResultTooLarge {
                        limit: self.envelope.result_limit,
                    }),
                }
            } else {
                self.failed(StoredOutcome::FailedChildren(report))
            });
        }
        self.reduce(graph).await
    }

    async fn map(self: &Arc<Self>) -> Result<Option<Outcome>, TaskStoreError> {
        let _phase = self.shared.metrics.graph_phase(MetricPhase::Map);
        let _execution = self
            .shared
            .execution()
            .await
            .ok_or(TaskStoreError::Unavailable)?;
        // 与 Normal 的 begin 相同：mapper 运行期间记录 started，让进程崩溃的 mapper 按接管次数收敛到 Lost。
        self.mark(TaskStatus::Mapping, true).await?;
        let future = self.target.runner.execute_mapper(
            self.envelope.payload.clone(),
            self.context(),
            GraphScope::Durable(self.clone()),
            self.envelope.result_limit,
        );
        let mapped = match catch_handler_panic(("task", self.target.runner.name()), future).await {
            Ok(mapped) => mapped,
            Err(panic) => return Ok(Some(self.panicked(PanicStage::Map, &panic))),
        };
        let state = match mapped {
            MapperExecution::Mapped => None,
            MapperExecution::Reducer(reducer) => {
                let state = catch_handler_panic_sync(|| {
                    reducer.snapshot(&self.shared.app, self.target.max_input_bytes)
                });
                match state {
                    Ok(Ok(state)) => Some(state),
                    Ok(Err(PayloadError::TooLarge)) => {
                        return Ok(Some(self.failed(
                            StoredOutcome::FailedMapperStateTooLarge {
                                limit: self.target.max_input_bytes,
                            },
                        )));
                    }
                    Ok(Err(_)) => return Ok(Some(self.failed(StoredOutcome::FailedCodec))),
                    Err(panic) => return Ok(Some(self.panicked(PanicStage::Map, &panic))),
                }
            }
            MapperExecution::MapError(error) => {
                return Ok(Some(self.failed(StoredOutcome::FailedMap(error))));
            }
            MapperExecution::ResultTooLarge => {
                return Ok(Some(self.failed(StoredOutcome::FailedResultTooLarge {
                    limit: self.envelope.result_limit,
                })));
            }
            MapperExecution::Codec => return Ok(Some(self.failed(StoredOutcome::FailedCodec))),
        };
        drop(_execution);
        let emission = self.emission.lock().await;
        if !emission.sealed {
            return Ok(Some(self.failed(StoredOutcome::FailedMapNotSealed)));
        }
        let checkpoint = GraphMapCheckpoint {
            root: self.lease.token,
            emitted: emission.emitted,
            mapper_state: state,
        };
        if !self
            .request(|| self.lease.store.checkpoint_graph_map(checkpoint.clone()))
            .await?
        {
            self.lease.revoke();
            return Err(TaskStoreError::Unavailable);
        }
        // 等待 child 期间没有用户代码运行，这段时间的进程失效不计接管。
        self.mark(TaskStatus::WaitingChildren, false).await?;
        Ok(None)
    }

    async fn mark(&self, status: TaskStatus, started: bool) -> Result<(), TaskStoreError> {
        if self
            .lease
            .mark(self.envelope.attempt, status, started)
            .await
        {
            return Ok(());
        }
        Err(self.lease.failure().unwrap_or(TaskStoreError::Unavailable))
    }

    async fn reduce(self: &Arc<Self>, graph: StoredGraph) -> Result<Outcome, TaskStoreError> {
        let _phase = self.shared.metrics.graph_phase(MetricPhase::Reduce);
        if !self
            .request(|| self.lease.store.begin_graph_reduce(self.lease.token))
            .await?
        {
            self.lease.revoke();
            return Err(TaskStoreError::Unavailable);
        }
        self.mark(TaskStatus::Reducing, true).await?;
        let state = graph.mapper_state.ok_or(TaskStoreError::CorruptRecord)?;
        if state.len() > self.target.max_input_bytes {
            return Err(TaskStoreError::CorruptRecord);
        }
        let app = &self.shared.app;
        let restored = catch_handler_panic_sync(|| self.target.runner.restore_reducer(app, &state));
        let reducer = match restored {
            Ok(Ok(reducer)) => reducer,
            Ok(Err(_)) => return Ok(self.failed(StoredOutcome::FailedCodec)),
            Err(panic) => return Ok(self.panicked(PanicStage::Reduce, &panic)),
        };
        let _execution = self
            .shared
            .execution()
            .await
            .ok_or(TaskStoreError::Unavailable)?;
        let future = reducer.execute(
            self.context(),
            GraphScope::Durable(self.clone()),
            self.envelope.result_limit,
        );
        Ok(
            match catch_handler_panic(("task", self.target.runner.name()), future).await {
                Ok(Execution::Success(bytes)) => {
                    (TaskStatus::Succeeded, StoredOutcome::Succeeded(bytes))
                }
                Ok(Execution::Reduce(bytes)) => self.failed(StoredOutcome::FailedReduce(bytes)),
                Ok(Execution::Business(bytes)) => self.failed(StoredOutcome::FailedBusiness(bytes)),
                Ok(Execution::ResultTooLarge) => self.failed(StoredOutcome::FailedResultTooLarge {
                    limit: self.envelope.result_limit,
                }),
                Ok(Execution::Codec | Execution::InputUnreadable) => {
                    self.failed(StoredOutcome::FailedCodec)
                }
                Err(panic) => self.panicked(PanicStage::Reduce, &panic),
            },
        )
    }

    /// drain 启动后立即结束本地持有等待，避免阻塞停机排空窗口。
    async fn hold_unless_draining(&self, duration: std::time::Duration) {
        tokio::select! {
            biased;
            () = self.shared.drain_started.cancelled() => {}
            () = tokio::time::sleep(duration) => {}
        }
    }

    fn failed(&self, outcome: StoredOutcome) -> Outcome {
        (TaskStatus::Failed, outcome)
    }

    fn panicked(&self, stage: PanicStage, panic: &CaughtPanic) -> Outcome {
        self.shared.metrics.record_panic(
            stage,
            self.envelope.mode,
            self.lease.token.id,
            self.target.kind,
            self.target.name,
            panic,
        );
        self.failed(StoredOutcome::FailedPanic)
    }

    fn new_definition(&self) -> Result<GraphDefinition, TaskStoreError> {
        let settings = &self.shared.settings;
        let definition = GraphDefinition {
            mode: self.envelope.mode,
            child_type: self.child.declaration.clone(),
            child_result_bytes: self.child.result_limit,
            max_children: u32::try_from(settings.map_per_root_children)
                .map_err(|_| TaskStoreError::InvalidRecord)?,
            max_bytes: settings.map_per_root_bytes as u64,
            max_in_flight: u32::try_from(settings.map_per_root_in_flight)
                .map_err(|_| TaskStoreError::InvalidRecord)?,
            reorder_window: u32::try_from(settings.map_reorder_window)
                .map_err(|_| TaskStoreError::InvalidRecord)?,
            cancelled_child_result: encode_bounded(
                &StoredResult {
                    kind: self.child.declaration.kind,
                    version: self.child.declaration.version,
                    outcome: StoredOutcome::Cancelled,
                },
                self.child.result_limit,
            )
            .map_err(|_| TaskStoreError::InvalidRecord)?,
        };
        definition.validate()?;
        Ok(definition)
    }

    /// 容量在建图时冻结，可能大于领取时按本机配置的预留；补不上时由调用方放回 root 交给有余量的执行者。
    fn reserve_memory(&self, graph: &StoredGraph) -> Result<Reservation, TaskStoreError> {
        let bytes = super::capacity::reservation(
            self.target.max_input_bytes,
            self.target.max_result_bytes,
            &self.child,
            graph.definition.max_children as usize,
        )
        .ok_or(TaskStoreError::InvalidRecord)?;
        let mut memory = self
            .memory
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let memory = memory.as_mut().ok_or(TaskStoreError::CorruptRecord)?;
        if !self.shared.graph_bytes_pool.accepts(bytes) {
            return Ok(Reservation::Exceeds(bytes));
        }
        if let Some(extra) = bytes.checked_sub(memory.bytes()).filter(|extra| *extra > 0) {
            let Some(extra) = self.shared.graph_bytes_pool.try_acquire(extra) else {
                return Ok(Reservation::Busy);
            };
            memory.merge(extra);
        }
        if !memory.shrink_bytes_to(bytes) {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(Reservation::Held)
    }
}

enum Reservation {
    Held,
    Busy,
    Exceeds(usize),
}
