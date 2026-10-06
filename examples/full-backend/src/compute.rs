use super::access::Operator;
use super::submission::with_client_key;
use super::tasks_api::status_name;
use super::ClientMessage;
use kxed::axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use kxed::prelude::*;
use kxed::TaskStatus;
use std::collections::BTreeSet;
use std::time::Duration;

const MIN_PARTITIONS: usize = 64;
/// 与 `config/tasks.toml` 的 `map.per_root_children` 一致，每个字符占一个 child。
const MAX_PARTITIONS: usize = 1024;
const MAPPER_DELAY: Duration = Duration::from_millis(15);
const PID_HEADER: HeaderName = HeaderName::from_static("x-kxed-mapper-pids");

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ComputeOutput {
    sequence: usize,
    segment: String,
    pid: u32,
}

#[derive(Debug, Deserialize, Serialize)]
struct ComputeResult {
    text: String,
    pids: usize,
}

#[task(output = ComputeOutput, max_input = 256, max_result = 256)]
#[derive(Debug)]
struct ComputeChild {
    sequence: usize,
    character: Option<char>,
}

impl NormalTask for ComputeChild {
    async fn run(self, _: &TaskCtx) -> std::result::Result<ComputeOutput, AppErr> {
        tokio::time::sleep(MAPPER_DELAY).await;
        Ok(ComputeOutput {
            sequence: self.sequence,
            segment: self
                .character
                .map(|character| character.to_uppercase().collect())
                .unwrap_or_default(),
            pid: std::process::id(),
        })
    }
}

#[task(child = ComputeChild, max_input = 8192, max_result = 256)]
struct ComputeFanout {
    text: String,
}

impl MapTask for ComputeFanout {
    type Child = ComputeChild;

    async fn map(self, ctx: &MapCtx<Self::Child>) -> std::result::Result<(), AppErr> {
        emit_partitions(ctx, &self.text).await
    }
}

#[task(
    child = ComputeChild,
    output = ComputeResult,
    max_input = 8192,
    max_result = 8192
)]
struct ComputeJob {
    text: String,
}

impl MapReduceTask for ComputeJob {
    type Child = ComputeChild;

    async fn map(&mut self, ctx: &MapCtx<Self::Child>) -> std::result::Result<(), AppErr> {
        emit_partitions(ctx, &self.text).await
    }

    async fn reduce(
        self,
        ctx: &ReduceCtx<ChildOutcomeOf<Self::Child>>,
    ) -> std::result::Result<ComputeResult, AppErr> {
        let mut slots: Vec<Option<ComputeOutput>> = Vec::new();
        let mut pids = BTreeSet::new();
        while let Some(child) = ctx.next().await.map_err(AppErr::internal)? {
            match child.outcome.as_ref() {
                TaskOutcome::Succeeded(output) => {
                    pids.insert(output.pid);
                    if slots.len() <= output.sequence {
                        slots.resize_with(output.sequence + 1, || None);
                    }
                    slots[output.sequence] = Some(output.clone());
                }
                other => return Err(AppErr::internal(format!("compute child failed: {other:?}"))),
            }
        }
        let mut text = String::new();
        for output in slots.into_iter().flatten() {
            text.push_str(&output.segment);
        }
        Ok(ComputeResult {
            text,
            pids: pids.len(),
        })
    }
}

/// 超限在提交前按字符数判 413：图容量与编码上限都按 `MAX_PARTITIONS` 推导，
/// 等到 Task 内部才失败只能变成 500。两次提交共用客户端的幂等键，键按声明分域。
#[utoipa::path(
    post, path = "/compute", tag = "tasks", request_body = ClientMessage,
    summary = "Uppercase text with a map Task", description = "Splits the text into one child Task per character across the cluster and joins the results.",
    params(("idempotency-key" = Option<String>, Header, description = "Client idempotency key shared by both submissions")),
    responses(
        (status = 200, description = "Uppercased text; x-kxed-mapper-pids lists the executing processes", body = String),
        (status = 413, description = "Text exceeds 1024 characters"),
    ),
)]
pub(super) async fn compute_report(
    _operator: Operator,
    headers: HeaderMap,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<(HeaderMap, String), AppErr> {
    let text = message.text.trim().to_owned();
    check_budget(&text)?;
    let map_options = with_client_key(TaskOptions::default(), &headers)?;
    let reduce_options = with_client_key(TaskOptions::default(), &headers)?;
    let map = ctx
        .submit(ComputeFanout { text: text.clone() }, map_options)
        .await?;
    let mapped = map.result().await?;
    if !matches!(mapped.as_ref(), TaskOutcome::Succeeded(_)) {
        return Err(unfinished("map", mapped.status()));
    }
    let reduced = ctx.submit(ComputeJob { text }, reduce_options).await?;
    let outcome = reduced.result().await?;
    let TaskOutcome::Succeeded(result) = outcome.as_ref() else {
        return Err(unfinished("reduce", outcome.status()));
    };
    let mut response = HeaderMap::new();
    response.insert(
        PID_HEADER,
        HeaderValue::from_str(&result.pids.to_string()).map_err(AppErr::internal)?,
    );
    Ok((response, format!("{}\n", result.text)))
}

async fn emit_partitions(
    ctx: &MapCtx<ComputeChild>,
    text: &str,
) -> std::result::Result<(), AppErr> {
    let mut children = Vec::with_capacity(MIN_PARTITIONS);
    for child in partitions(text)? {
        let key = ChildKey::new(child.sequence.to_string()).map_err(AppErr::internal)?;
        children.push((key, child));
    }
    ctx.emit_children(children)
        .await
        .map_err(AppErr::internal)?;
    ctx.seal().await.map_err(AppErr::internal)
}

/// 响应体只给阶段与终态名：失败原因来自 Task 内部，不进 HTTP。
fn unfinished(stage: &str, status: TaskStatus) -> AppErr {
    let message = format!("{stage} ended as {}", status_name(status));
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, message).with_code("compute_unfinished")
}

fn check_budget(text: &str) -> std::result::Result<(), AppErr> {
    if text.chars().nth(MAX_PARTITIONS).is_some() {
        return Err(AppErr::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("compute text exceeds {MAX_PARTITIONS} characters"),
        ));
    }
    Ok(())
}

fn partitions(text: &str) -> std::result::Result<Vec<ComputeChild>, AppErr> {
    let text = text.trim();
    check_budget(text)?;
    let mut inputs = Vec::with_capacity(MIN_PARTITIONS);
    for (sequence, character) in text.chars().enumerate() {
        inputs.push(ComputeChild {
            sequence,
            character: Some(character),
        });
    }
    inputs.extend((inputs.len()..MIN_PARTITIONS).map(|sequence| ComputeChild {
        sequence,
        character: None,
    }));
    Ok(inputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::TaskSpec;

    #[test]
    fn partitions_preserve_unicode_and_supply_parallel_work() {
        let inputs = partitions("  Straße  ").unwrap();
        assert_eq!(inputs.len(), MIN_PARTITIONS);
        let text = inputs
            .iter()
            .filter_map(|partition| partition.character)
            .collect::<String>();
        assert_eq!(text, "Straße");
    }

    /// postcard 的 String 长度前缀最多 3 字节，结果里的 usize 最多 10 字节。
    #[test]
    fn encoded_limits_cover_the_widest_accepted_input() {
        let widest_upper = (0..=char::MAX as u32)
            .filter_map(char::from_u32)
            .map(|character| character.to_uppercase().map(char::len_utf8).sum::<usize>())
            .max()
            .unwrap();
        let input = 4 * MAX_PARTITIONS + 3;
        assert!(input <= ComputeFanout::MAX_ENCODED_INPUT_BYTES);
        assert!(input <= ComputeJob::MAX_ENCODED_INPUT_BYTES);
        assert!(widest_upper * MAX_PARTITIONS + 13 <= ComputeJob::MAX_ENCODED_RESULT_BYTES);
        assert!(widest_upper + 20 <= ComputeChild::MAX_ENCODED_RESULT_BYTES);
    }

    #[test]
    fn partitions_reject_work_beyond_the_operation_budget() {
        let text = "x".repeat(MAX_PARTITIONS + 1);
        assert_eq!(
            partitions(&text).unwrap_err().status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }
}
