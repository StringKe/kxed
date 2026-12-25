use super::TaskService;
use crate::task::storage::NameCount;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::atomic::Ordering;
use std::time::Duration;

const GAUGE: &str = "kxed_task_unregistered_name_records";

impl TaskService {
    /// 声明安装之后核对一次存储：没有任何声明或别名认领的未结束记录不会再被领取，逐组写 warn 并计入 gauge。
    /// 普查失败或超时只写 warn，不拒绝启动，大表上的一次慢扫描不能挡住与它无关的业务。
    pub(crate) async fn census_names(&self, budget: Duration) {
        let Some(durable) = self.inner.durable.get() else {
            return;
        };
        let counts = match tokio::time::timeout(budget, durable.store.name_census()).await {
            Ok(Ok(counts)) => counts,
            Ok(Err(error)) => {
                tracing::warn!(%error, "Task name census failed; records left by renamed or removed declarations are not reported");
                return;
            }
            Err(_) => {
                tracing::warn!(
                    timeout_ms = budget.as_millis() as u64,
                    "Task name census timed out; records left by renamed or removed declarations are not reported"
                );
                return;
            }
        };
        let declared: HashSet<(u64, String, u32)> = self
            .inner
            .registry
            .stored_declarations(None)
            .into_iter()
            .map(|declaration| (declaration.kind, declaration.name, declaration.version))
            .collect();
        let mut unregistered = 0;
        for NameCount {
            key,
            name,
            version,
            pending,
        } in counts
        {
            if declared.contains(&(key, name.clone(), version)) {
                continue;
            }
            unregistered += pending;
            tracing::warn!(
                key,
                name,
                version,
                pending,
                "stored Tasks match no registered declaration or alias and will not run; add #[task(aliases = [..])] or redeploy the old declaration"
            );
        }
        self.inner
            .unregistered_identities
            .store(unregistered, Ordering::Release);
    }

    pub(super) fn unregistered_identities(&self) -> u64 {
        self.inner.unregistered_identities.load(Ordering::Acquire)
    }
}

pub(super) fn render_unregistered(output: &mut String, records: u64) {
    let _ = writeln!(
        output,
        "# HELP {GAUGE} Unfinished stored Tasks whose name matched no registered declaration or alias at startup."
    );
    let _ = writeln!(output, "# TYPE {GAUGE} gauge");
    let _ = writeln!(output, "{GAUGE} {records}");
}
