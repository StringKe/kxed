use super::*;
use crate::task::{TaskSettings, DEFAULT_TASK_QUEUE};
use kxed_core::command::{CommandExit, USAGE_CODE};
use kxed_core::StatusCode;
use serde_json::json;

#[test]
fn pause_durations_read_the_usual_spellings() {
    let parse = |text: &str| text.parse::<PauseFor>();
    assert_eq!(parse("90s"), Ok(PauseFor(Duration::from_secs(90))));
    assert_eq!(parse("10m"), Ok(PauseFor(Duration::from_secs(600))));
    assert_eq!(parse("2h30m"), Ok(PauseFor(Duration::from_secs(9000))));
    for invalid in ["", "soon", "-5m"] {
        let error = parse(invalid).unwrap_err();
        assert!(error.contains("not a duration"), "{invalid}: {error}");
    }
}

#[test]
fn a_wrong_queue_name_or_value_is_a_usage_error_and_storage_errors_keep_their_mapping() {
    let unknown = refused(QueueControlError::UnknownQueue {
        name: "reprots".to_owned(),
        known: "default, reports".to_owned(),
    });
    assert_eq!(unknown.code(), Some(USAGE_CODE));
    assert_eq!(unknown.command_exit(), Some(CommandExit::Usage));
    let message = unknown.to_string();
    assert!(message.contains("reprots"), "{message}");
    assert!(message.contains("default, reports"), "{message}");
    for invalid in [
        QueueControlError::InvalidDuration,
        QueueControlError::InvalidConcurrency { limit: 8 },
    ] {
        assert_eq!(refused(invalid).code(), Some(USAGE_CODE));
    }
    let timeout = refused(QueueControlError::Timeout);
    assert_eq!(
        timeout,
        AppErr::from(crate::task::TaskControlError::Timeout)
    );
    let invalid = AppErr::from(QueueControlError::InvalidDuration);
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    assert_eq!(invalid.code(), Some("task_invalid_queue_control"));
}

/// 覆盖值写进控制行后回显当前并发，`--reset-concurrency` 回到配置值；越界取值与写错的队列名是用法错误。
#[tokio::test]
async fn the_update_command_overrides_and_resets_the_concurrency() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    let concurrency = |output: Output| output.to_json()["concurrency"].clone();
    let narrowed = adjusted(&service, DEFAULT_TASK_QUEUE, Some(1))
        .await
        .unwrap();
    assert_eq!(concurrency(narrowed), json!(1));
    let reset = adjusted(&service, DEFAULT_TASK_QUEUE, None).await.unwrap();
    assert_eq!(concurrency(reset), serde_json::Value::Null);
    let limit = service.settings().concurrency;
    for invalid in [0, limit + 1] {
        let error = adjusted(&service, DEFAULT_TASK_QUEUE, Some(invalid))
            .await
            .unwrap_err();
        assert_eq!(error.command_exit(), Some(CommandExit::Usage), "{invalid}");
    }
    let unknown = adjusted(&service, "reprots", Some(1)).await.unwrap_err();
    assert_eq!(unknown.code(), Some(USAGE_CODE));
    service.shutdown().await.unwrap();
}

/// 暂停与并发覆盖在表里各占一列；未配置的 default 没有并发上限，写成空值。
#[tokio::test]
async fn the_list_shows_pause_state_and_concurrency_per_queue() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.pause_queue(DEFAULT_TASK_QUEUE).await.unwrap();
    let table = listed(service.queue_states().await.unwrap());
    let default = &table.rows()[0];
    assert_eq!(default[0].text(), DEFAULT_TASK_QUEUE);
    assert_eq!(default[1].text(), "true");
    assert_eq!(default[2].text(), "-");
    assert_eq!(default[3].text(), "-");
    service.resume_queue(DEFAULT_TASK_QUEUE).await.unwrap();
    let table = listed(service.queue_states().await.unwrap());
    assert_eq!(table.rows()[0][1].text(), "false");
    service.shutdown().await.unwrap();
    assert_eq!(listed(Vec::new()).empty_message(), "No Task queues.");
}

fn assert_dry_run_note(output: &Output) {
    let notes = match output.body() {
        Output::Record(record) => record.notes(),
        other => panic!("expected record, got {other:?}"),
    };
    assert!(
        notes.iter().any(|note| note.starts_with("dry-run:")),
        "missing dry-run note in {notes:?}"
    );
}

#[tokio::test]
async fn queue_pause_resume_and_update_dry_run_leave_control_state_untouched() {
    let service = TaskService::new(TaskSettings::default()).unwrap();

    let pause = preview_pause(&service, DEFAULT_TASK_QUEUE, Some(Duration::from_secs(90)))
        .await
        .unwrap();
    assert_eq!(pause.to_json()["dry_run"], json!(true));
    assert_eq!(pause.to_json()["would_pause"], json!(true));
    assert_eq!(pause.to_json()["currently_paused"], json!(false));
    assert_eq!(pause.to_json()["duration_secs"], json!(90));
    assert_dry_run_note(&pause);
    assert!(!service.queue_states().await.unwrap()[0].paused);

    let zero_err = preview_pause(&service, DEFAULT_TASK_QUEUE, Some(Duration::ZERO))
        .await
        .unwrap_err();
    assert_eq!(zero_err.code(), Some(USAGE_CODE));

    service.pause_queue(DEFAULT_TASK_QUEUE).await.unwrap();
    let resume = preview_resume(&service, DEFAULT_TASK_QUEUE).await.unwrap();
    assert_eq!(resume.to_json()["dry_run"], json!(true));
    assert_eq!(resume.to_json()["would_resume"], json!(true));
    assert_eq!(resume.to_json()["currently_paused"], json!(true));
    assert_dry_run_note(&resume);
    assert!(service.queue_states().await.unwrap()[0].paused);

    let update = preview_update(&service, DEFAULT_TASK_QUEUE, Some(2))
        .await
        .unwrap();
    assert_eq!(update.to_json()["dry_run"], json!(true));
    assert_eq!(update.to_json()["would_set_concurrency"], json!(2));
    assert_eq!(
        update.to_json()["current_concurrency"],
        serde_json::Value::Null
    );
    assert_dry_run_note(&update);
    assert_eq!(service.queue_states().await.unwrap()[0].concurrency, None);

    let limit = service.settings().concurrency;
    assert_eq!(
        preview_update(&service, DEFAULT_TASK_QUEUE, Some(limit + 1))
            .await
            .unwrap_err()
            .code(),
        Some(USAGE_CODE)
    );
    assert_eq!(
        preview_resume(&service, "reprots")
            .await
            .unwrap_err()
            .code(),
        Some(USAGE_CODE)
    );

    service.shutdown().await.unwrap();
}
