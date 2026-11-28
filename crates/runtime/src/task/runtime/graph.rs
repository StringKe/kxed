use super::{Execution, RuntimeShared};
use crate::task::codec::encode_payload;
use crate::task::entry::{Entry, StoredOutcome, WorkItem};
use crate::task::graph::{ChildWork, GraphRoot, MapperJob, ReducerJob};
use crate::task::{MapReport, TaskStatus};
use std::sync::Arc;
use tokio::time::Instant;

impl RuntimeShared {
    pub(super) fn start_graph(self: &Arc<Self>, entry: Arc<Entry>, work: WorkItem) -> MapperJob {
        entry.begin_mapping();
        let (root, job) = GraphRoot::new(self, entry, work);
        self.graphs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(root.entry.id, root.clone());
        self.graph_order
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push_back(root.entry.id);
        job
    }

    pub(super) fn pop_graph_child(&self, now: Instant) -> Option<(Arc<GraphRoot>, ChildWork)> {
        let count = self
            .graph_order
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len();
        for _ in 0..count {
            let id = {
                let mut order = self
                    .graph_order
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                let id = order.pop_front()?;
                order.push_back(id);
                id
            };
            let root = self
                .graphs
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .get(&id)
                .cloned();
            if let Some(root) = root {
                if let Some(work) = root.take_child(now) {
                    return Some((root, work));
                }
            }
        }
        None
    }

    pub(super) fn pop_reducer(&self) -> Option<ReducerJob> {
        let roots = self.graph_roots();
        roots.into_iter().find_map(|root| root.take_reducer())
    }

    pub(super) fn settle_graphs(&self, now: Instant) {
        for root in self.graph_roots() {
            if root.entry.is_terminal() {
                self.remove_graph(&root);
                continue;
            }
            if root.deadline.is_some_and(|deadline| now >= deadline) {
                self.finish_graph(
                    root,
                    TaskStatus::DeadlineExceeded,
                    StoredOutcome::DeadlineExceeded,
                );
                continue;
            }
            if root.entry.cancellation.is_cancelled() {
                self.finish_graph(root, TaskStatus::Cancelled, StoredOutcome::Cancelled);
                continue;
            }
            if let Some(report) = root.map_report_if_ready() {
                self.finish_map(root, report);
            }
        }
    }

    pub(super) fn finish_map(&self, root: Arc<GraphRoot>, report: MapReport) {
        if report.has_all_succeeded() {
            let outcome = match encode_payload(&report, root.result_limit) {
                Ok(bytes) => StoredOutcome::Succeeded(bytes),
                Err(_) => StoredOutcome::FailedResultTooLarge {
                    limit: root.result_limit,
                },
            };
            let status = if matches!(outcome, StoredOutcome::Succeeded(_)) {
                TaskStatus::Succeeded
            } else {
                TaskStatus::Failed
            };
            self.finish_graph(root, status, outcome);
        } else {
            self.finish_graph(
                root,
                TaskStatus::Failed,
                StoredOutcome::FailedChildren(report),
            );
        }
    }

    pub(super) fn finish_graph_execution(&self, root: Arc<GraphRoot>, execution: Execution) {
        let (status, outcome) = match execution {
            Execution::Success(bytes) => (TaskStatus::Succeeded, StoredOutcome::Succeeded(bytes)),
            Execution::Business(bytes) => {
                (TaskStatus::Failed, StoredOutcome::FailedBusiness(bytes))
            }
            Execution::Reduce(bytes) => (TaskStatus::Failed, StoredOutcome::FailedReduce(bytes)),
            Execution::ResultTooLarge => (
                TaskStatus::Failed,
                StoredOutcome::FailedResultTooLarge {
                    limit: root.result_limit,
                },
            ),
            Execution::Codec | Execution::InputUnreadable => {
                (TaskStatus::Failed, StoredOutcome::FailedCodec)
            }
        };
        self.finish_graph(root, status, outcome);
    }

    pub(super) fn finish_graph(
        &self,
        root: Arc<GraphRoot>,
        status: TaskStatus,
        outcome: StoredOutcome,
    ) {
        let won = self.finish(root.entry.clone(), status, outcome);
        if won || root.entry.is_terminal() {
            self.remove_graph(&root);
        }
    }

    pub(super) fn next_graph_timer(&self) -> Option<Instant> {
        self.graph_roots()
            .into_iter()
            .filter_map(|root| root.next_timer())
            .min()
    }

    pub(super) fn clear_graphs(&self) {
        let roots = {
            let mut graphs = self
                .graphs
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            graphs.drain().map(|(_, root)| root).collect::<Vec<_>>()
        };
        self.graph_order
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        for root in roots {
            root.close();
        }
    }

    fn graph_roots(&self) -> Vec<Arc<GraphRoot>> {
        self.graphs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .cloned()
            .collect()
    }

    fn remove_graph(&self, root: &Arc<GraphRoot>) {
        self.graphs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&root.entry.id);
        root.close();
        self.stop_running(root.entry.id);
    }
}
