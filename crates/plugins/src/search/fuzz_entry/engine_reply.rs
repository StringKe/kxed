//! fuzz target `search_engine_reply` 的入口：首字节为偶数时其余字节是 Typesense 导入的逐行结果，为奇数时是 Meilisearch 的 task 状态。
//! 回包来自外部引擎，可能带文档字段值：解码失败与逐条失败只能是固定文本，task 失败原因只带合法的错误码。

use crate::search::meilisearch::task::{self, Outcome, TaskStatus};
use crate::search::typesense::write::{import_results, settle_imports};
use crate::search::{OperationOutcome, SearchError};

const MALFORMED: &str = "typesense import returned a malformed result line";
const REJECTED: &str = "typesense import rejected the document";
const OPERATION: &str = "upsert_batch";

/// 回包解码成功时返回 true。
pub fn engine_reply(data: &[u8]) -> bool {
    let Some((selector, body)) = data.split_first() else {
        return false;
    };
    if selector % 2 == 0 {
        typesense_import(body)
    } else {
        meilisearch_task(body)
    }
}

fn typesense_import(body: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    let results = match import_results(text) {
        Ok(results) => results,
        Err(error) => {
            assert_eq!(error, SearchError::Engine(MALFORMED.to_owned()));
            return false;
        }
    };
    let positions: Vec<usize> = (0..results.len()).collect();
    let mut outcomes = vec![OperationOutcome::Applied; results.len()];
    settle_imports(&mut outcomes, &positions, &results).expect("one result per document");
    for outcome in &outcomes {
        assert!(
            matches!(outcome, OperationOutcome::Applied)
                || *outcome == OperationOutcome::Failed(REJECTED.to_owned())
        );
    }
    let more: Vec<usize> = (0..=results.len()).collect();
    let mut short = vec![OperationOutcome::Applied; more.len()];
    let missing = settle_imports(&mut short, &more, &results);
    assert!(matches!(missing, Err(SearchError::Engine(_))));
    true
}

fn meilisearch_task(body: &[u8]) -> bool {
    let Ok(status) = serde_json::from_slice::<TaskStatus>(body) else {
        return false;
    };
    let Some(Outcome::Failed(failure)) = task::terminal(status) else {
        return true;
    };
    let reason = failure.reason(OPERATION);
    let code = reason
        .strip_prefix("meilisearch upsert_batch task failed with code ")
        .expect("the reason names the operation");
    assert!(
        code == "unknown"
            || (!code.is_empty()
                && code.len() <= 64
                && code.bytes().all(|byte| byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || byte == b'_')),
        "{reason}"
    );
    let expected = if failure.transient() {
        SearchError::Unavailable
    } else {
        SearchError::Engine(reason)
    };
    assert_eq!(failure.error(OPERATION), expected);
    true
}

/// 合法种子：成功与失败混排、空回包的导入结果；成功、进行中、带消息的输入类失败、被取消与错误码不合法的系统失败。
pub fn engine_reply_seeds() -> Vec<Vec<u8>> {
    let typesense = [
        "{\"success\":true}\n{\"success\":false,\"error\":\"bad\",\"document\":\"{\\\"title\\\":\\\"secret\\\"}\"}\n",
        "",
    ];
    let meilisearch = [
        r#"{"status":"succeeded"}"#,
        r#"{"status":"processing"}"#,
        r#"{"status":"failed","error":{"code":"invalid_document_id","type":"invalid_request","message":"secret value"}}"#,
        r#"{"status":"canceled"}"#,
        r#"{"status":"failed","error":{"code":"Bad Code!","type":"system"}}"#,
    ];
    let mut seeds: Vec<Vec<u8>> = typesense
        .iter()
        .map(|body| [&[0u8][..], body.as_bytes()].concat())
        .collect();
    seeds.extend(
        meilisearch
            .iter()
            .map(|body| [&[1u8][..], body.as_bytes()].concat()),
    );
    seeds
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_seed_decodes_and_garbage_is_refused() {
        for seed in super::engine_reply_seeds() {
            assert!(super::engine_reply(&seed), "{seed:?}");
        }
        assert!(!super::engine_reply(b""));
        assert!(!super::engine_reply(b"\x00not json"));
        assert!(!super::engine_reply(b"\x01{\"status\":7}"));
    }
}
