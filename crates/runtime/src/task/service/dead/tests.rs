use super::{DeadLetter, DeadLetterFailure, DeadLetterPage, DeadLetterQuery, DeadLetterReplay};
use crate::task::{TaskBacklog, TaskControlError, TaskId};
use kxed_core::CallFailure;
use serde_json::json;
use std::time::{Duration, UNIX_EPOCH};

/// 运维端点直接返回读模型：id 是文本，死信时刻是 Unix 毫秒，重放结果按条目成对象。
#[test]
fn dead_letter_and_backlog_read_models_serialize_to_the_documented_json() {
    let id = TaskId::from_bytes([1; 16]);
    let replaced = TaskId::from_bytes([2; 16]);
    let page = DeadLetterPage {
        letters: vec![DeadLetter {
            id,
            name: "mail".to_owned(),
            failed_at: UNIX_EPOCH + Duration::from_millis(1_234),
            failure: Some(DeadLetterFailure {
                code: "smtp_down",
                message: "relay refused".to_owned(),
            }),
        }],
        next: None,
    };
    let letter = json!({
        "id": id.to_string(),
        "name": "mail",
        "failed_at_ms": 1_234,
        "failure": { "code": "smtp_down", "message": "relay refused" },
    });
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        json!({ "letters": [letter], "next": null })
    );

    let replay = DeadLetterReplay {
        replayed: vec![(id, replaced)],
        failed: vec![(replaced, TaskControlError::NotFound)],
        next: None,
        interrupted: None,
    };
    let finished = serde_json::to_value(&replay).unwrap();
    assert_eq!(
        finished["replayed"],
        json!([{ "id": id.to_string(), "task_id": replaced.to_string() }])
    );
    assert_eq!(finished["failed"][0]["id"], replaced.to_string());
    assert_eq!(
        finished["failed"][0]["code"],
        TaskControlError::NotFound.code()
    );
    assert_eq!(finished["interrupted"], json!(null));
    let interrupted = DeadLetterReplay {
        interrupted: Some(TaskControlError::Timeout),
        ..replay
    };
    assert_eq!(
        serde_json::to_value(&interrupted).unwrap()["interrupted"],
        json!({
            "code": TaskControlError::Timeout.code(),
            "message": TaskControlError::Timeout.to_string(),
        })
    );

    let query: DeadLetterQuery = serde_json::from_value(json!({ "name": "mail" })).unwrap();
    assert_eq!(
        query,
        DeadLetterQuery {
            name: Some("mail".to_owned()),
            ..DeadLetterQuery::default()
        },
        "omitted fields take the defaults"
    );

    let backlog = TaskBacklog {
        name: "mail".to_owned(),
        unfinished: 2,
        queued: 2,
        ..TaskBacklog::default()
    };
    let backlog = serde_json::to_value(&backlog).unwrap();
    assert_eq!(backlog["name"], "mail");
    assert_eq!(backlog["queued"], 2);
}
