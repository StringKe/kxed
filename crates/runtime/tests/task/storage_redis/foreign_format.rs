use super::support::{admission, claim, Fixture};
use bytes::Bytes;
use fred::interfaces::LuaInterface;
use kxed_runtime::task::storage::{TaskAdmission, TaskCheckpoint, TaskStore};
use kxed_runtime::task::{TaskId, TaskStatus};

const READABLE: &[u8] = &[4, 5];
/// 未传 ARGV 时删除 `input_format` 字段，构造缺格式号字段的记录。
const SET_FORMAT: &str = "local m = cjson.decode(redis.call('HGET', KEYS[1], 'm')); m.input_format = tonumber(ARGV[1]); return redis.call('HSET', KEYS[1], 'm', cjson.encode(m))";

async fn set_format(fixture: &Fixture, id: TaskId, format: Option<u8>) {
    let key = format!("{}:task:{id}", fixture.base());
    let argv: Vec<String> = format.iter().map(u8::to_string).collect();
    let _: i64 = fixture
        .client
        .eval(SET_FORMAT, vec![key], argv)
        .await
        .unwrap();
}

fn with(input: &'static [u8]) -> TaskAdmission {
    TaskAdmission {
        input: Bytes::from_static(input),
        ..admission()
    }
}

async fn listed(fixture: &Fixture) -> Vec<(TaskId, u8)> {
    let records = fixture.store.foreign_format_records(READABLE, 16);
    let mut found: Vec<_> = records
        .await
        .unwrap()
        .into_iter()
        .map(|record| (record.id, record.format))
        .collect();
    found.sort();
    found
}

fn sorted(mut expected: Vec<(TaskId, u8)>) -> Vec<(TaskId, u8)> {
    expected.sort();
    expected
}

/// 列出时读取元数据记录的格式号，与输入首字节不一致时以元数据为准；检查点改写输入后同步更新格式号，缺格式号字段的记录回退读取输入首字节。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn foreign_formats_follow_the_latest_input_and_fall_back_to_first_byte() {
    let fixture = Fixture::new().await;
    let (readable, foreign, unmarked, marked) =
        (with(&[5, 1]), with(&[9, 1]), with(&[7, 1]), with(&[5, 1]));
    for record in [&readable, &foreign, &unmarked, &marked] {
        fixture.store.admit(record.clone()).await.unwrap();
    }
    set_format(&fixture, unmarked.id, None).await;
    set_format(&fixture, marked.id, Some(8)).await;
    let expected = sorted(vec![(foreign.id, 9), (unmarked.id, 7), (marked.id, 8)]);
    assert_eq!(listed(&fixture).await, expected);
    set_format(&fixture, marked.id, Some(5)).await;
    let claimed = fixture.store.claim(claim(1)).await.unwrap();
    assert_eq!(claimed.len(), 4);
    for task in claimed {
        let input: &'static [u8] = if task.admission.id == readable.id {
            &[9, 2]
        } else if task.admission.id == foreign.id {
            &[5, 2]
        } else {
            continue;
        };
        let checkpoint = TaskCheckpoint {
            input: Bytes::from_static(input),
            due_unix_ms: 0,
            status: TaskStatus::Running,
            attempt: 0,
            sequence: 1,
        };
        let lease = task.lease.unwrap();
        assert!(fixture.store.checkpoint(lease, checkpoint).await.unwrap());
    }
    let expected = sorted(vec![(readable.id, 9), (unmarked.id, 7)]);
    assert_eq!(listed(&fixture).await, expected);
    fixture.close().await;
}
