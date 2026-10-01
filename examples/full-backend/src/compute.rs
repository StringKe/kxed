use super::access::Operator;
use super::submission::{submit_error, with_client_key, SubmitErr};
use super::tasks_api::{result_error, service as task_service};
use super::ClientMessage;
use kxed::axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use kxed::prelude::*;
use kxed::TaskSpec;
use std::collections::BTreeSet;
use std::time::Duration;

const MIN_PARTITIONS: usize = 64;
/// 与 `config/tasks.toml` 的 `map.per_root_children` 一致，每个字符占一个 child。
const MAX_PARTITIONS: usize = 1024;
const MAPPER_DELAY: Duration = Duration::from_millis(15);
const PID_HEADER: HeaderName = HeaderName::from_static("x-kxed-mapper-pids");

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
struct ComputeOutput {
    sequence: usize,
    segment: String,
    pid: u32,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
struct ComputeResult {
    text: String,
    pids: usize,
}

#[task(
    mode = "normal",
    output = ComputeOutput,
    error = String,
    max_input = 256,
    max_result = 256,
    kind = 6102
)]
#[derive(Debug)]
struct ComputeChild {
    sequence: usize,
    character: Option<char>,
}

impl NormalTask for ComputeChild {
    fn run(
        self,
        _: TaskContext,
    ) -> TaskFuture<'static, std::result::Result<ComputeOutput, String>> {
        Box::pin(async move {
            tokio::time::sleep(MAPPER_DELAY).await;
            Ok(ComputeOutput {
                sequence: self.sequence,
                segment: self
                    .character
                    .map(|character| character.to_uppercase().collect())
                    .unwrap_or_default(),
                pid: std::process::id(),
            })
        })
    }
}

#[task(
    mode = "map",
    child = ComputeChild,
    error = String,
    max_input = 8192,
    max_result = 256,
    kind = 6103
)]
struct ComputeFanout {
    text: String,
}

impl MapTask for ComputeFanout {
    type Child = ComputeChild;

    fn map(
        self,
        context: MapContext<Self::Child>,
    ) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move { emit_partitions(&context, &self.text).await })
    }
}

#[task(
    mode = "map_reduce",
    child = ComputeChild,
    output = ComputeResult,
    error = String,
    max_input = 8192,
    max_result = 8192,
    kind = 6104
)]
struct ComputeJob {
    text: String,
}

impl MapReduceTask for ComputeJob {
    type Child = ComputeChild;

    fn map<'a>(
        &'a mut self,
        context: MapContext<Self::Child>,
    ) -> TaskFuture<'a, std::result::Result<(), String>> {
        let text = self.text.clone();
        Box::pin(async move { emit_partitions(&context, &text).await })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<Self::Child>>,
    ) -> TaskFuture<'a, std::result::Result<ComputeResult, String>> {
        Box::pin(async move {
            let mut slots: Vec<Option<ComputeOutput>> = Vec::new();
            let mut pids = BTreeSet::new();
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                match child.outcome.as_ref() {
                    TaskOutcome::Succeeded(output) => {
                        pids.insert(output.pid);
                        if slots.len() <= output.sequence {
                            slots.resize_with(output.sequence + 1, || None);
                        }
                        slots[output.sequence] = Some(output.clone());
                    }
                    other => return Err(format!("compute child failed: {other:?}")),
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
        })
    }
}

/// 超限在提交前按字符数判 413：图容量与编码上限都按 `MAX_PARTITIONS` 推导，
/// 等到 Task 内部才失败只能变成 500。两次提交共用客户端的幂等键，键按声明分域。
pub(super) async fn compute_report(
    _operator: Operator,
    headers: HeaderMap,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> std::result::Result<(HeaderMap, String), SubmitErr> {
    let text = message.text.trim().to_owned();
    check_budget(&text)?;
    let service = task_service(&ctx)?;
    let map_options = TaskOptions::new(ComputeFanout::MAX_ENCODED_RESULT_BYTES)
        .map_err(|error| AppErr::message(error.to_string()))?;
    let reduce_options = TaskOptions::new(ComputeJob::MAX_ENCODED_RESULT_BYTES)
        .map_err(|error| AppErr::message(error.to_string()))?;
    let map_options = with_client_key(map_options, &headers)?;
    let reduce_options = with_client_key(reduce_options, &headers)?;
    let map = ComputeFanout { text: text.clone() }
        .submit(&service, map_options)
        .await
        .map_err(submit_error)?;
    let mapped = map.result().await.map_err(result_error)?;
    if !matches!(mapped.as_ref(), TaskOutcome::Succeeded(_)) {
        return Err(AppErr::message(format!("map failed: {mapped:?}")).into());
    }
    let reduced = ComputeJob { text }
        .submit(&service, reduce_options)
        .await
        .map_err(submit_error)?;
    let outcome = reduced.result().await.map_err(result_error)?;
    let TaskOutcome::Succeeded(result) = outcome.as_ref() else {
        return Err(AppErr::message(format!("compute failed: {outcome:?}")).into());
    };
    let mut response = HeaderMap::new();
    response.insert(
        PID_HEADER,
        HeaderValue::from_str(&result.pids.to_string())
            .map_err(|error| AppErr::message(error.to_string()))?,
    );
    Ok((response, format!("{}\n", result.text)))
}

async fn emit_partitions(
    context: &MapContext<ComputeChild>,
    text: &str,
) -> std::result::Result<(), String> {
    let mut children = Vec::with_capacity(MIN_PARTITIONS);
    for child in partitions(text).map_err(|error| error.to_string())? {
        let key = ChildKey::new(child.sequence.to_string()).map_err(|error| error.to_string())?;
        children.push((key, child));
    }
    context
        .emit_all(children)
        .await
        .map_err(|error| error.to_string())?;
    context.seal().await.map_err(|error| error.to_string())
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
