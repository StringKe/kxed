use super::*;

async fn runtime() -> Arc<Runtime> {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime")
}

fn metrics(runtime: &Runtime) -> String {
    let mut output = String::new();
    runtime.topics.render_metrics(&mut output);
    output
}

#[tokio::test]
async fn a_connection_joins_exactly_its_topic_capacity_and_reuses_a_left_slot() {
    let runtime = runtime().await;
    let (context, _receiver) = new_connection(&runtime);
    for index in 0..TOPICS_PER_CONNECTION_CAPACITY {
        context
            .join(&format!("room-{index}"))
            .expect("join within the connection capacity");
    }
    assert_eq!(context.join("room-overflow"), Err(Reject::Busy));
    context
        .join("room-0")
        .expect("rejoining an existing topic takes no new slot");
    assert!(
        metrics(&runtime).contains("kxed_topic_admission_reject_total{scope=\"connection\"} 1")
    );

    context.leave("room-0").expect("leave");
    context
        .join("room-overflow")
        .expect("a left slot admits a new topic");
    context.close().expect("close");
    runtime.shutdown().await.expect("shutdown");
}

/// 进程上限 65536 恰好是 256 条连接各加入 256 个 topic；共用 topic 名，key 字节预算不会先触发。
#[tokio::test]
async fn process_topic_memberships_admit_exactly_their_capacity_and_recover_after_leave() {
    let runtime = runtime().await;
    let process_capacity = 65_536;
    let connections = process_capacity / TOPICS_PER_CONNECTION_CAPACITY;
    let mut contexts = Vec::new();
    for _ in 0..connections {
        let (context, receiver) = new_connection(&runtime);
        for index in 0..TOPICS_PER_CONNECTION_CAPACITY {
            context
                .join(&format!("shared-{index}"))
                .expect("join within the process capacity");
        }
        contexts.push((context, receiver));
    }
    assert!(metrics(&runtime).contains(&format!("kxed_topic_memberships {process_capacity}\n")));
    let (extra, _extra_receiver) = new_connection(&runtime);
    assert_eq!(extra.join("shared-0"), Err(Reject::Busy));
    assert!(metrics(&runtime).contains("kxed_topic_admission_reject_total{scope=\"process\"} 1"));

    contexts[0].0.leave("shared-0").expect("leave");
    extra
        .join("shared-0")
        .expect("a released membership admits another connection");
    assert_eq!(extra.join("shared-1"), Err(Reject::Busy));
    for (context, _) in &contexts {
        for index in 0..TOPICS_PER_CONNECTION_CAPACITY {
            context.leave(&format!("shared-{index}")).expect("leave");
        }
    }
    extra.leave("shared-0").expect("leave");
    assert!(metrics(&runtime).contains("kxed_topic_memberships 0\n"));
    runtime.shutdown().await.expect("shutdown");
}

/// 16MiB 恰好放下 256 个 65535 字节 topic 名再加一个 256 字节名；topic 名只按不同名字计费一次。
#[tokio::test]
async fn topic_key_bytes_admit_exactly_their_budget_and_return_when_the_topic_empties() {
    let runtime = runtime().await;
    let key_capacity = 16 * 1024 * 1024;
    let long = |index: usize| format!("{index:05}{}", "k".repeat(u16::MAX as usize - 5));
    let (first, _first_receiver) = new_connection(&runtime);
    for index in 0..TOPICS_PER_CONNECTION_CAPACITY {
        first
            .join(&long(index))
            .expect("long topic within the key byte budget");
    }
    let remaining = key_capacity - TOPICS_PER_CONNECTION_CAPACITY * u16::MAX as usize;
    let (second, _second_receiver) = new_connection(&runtime);
    assert_eq!(second.join(&"r".repeat(remaining + 1)), Err(Reject::Busy));
    second
        .join(&"r".repeat(remaining))
        .expect("the exact remaining key bytes are admitted");
    second
        .join(&long(0))
        .expect("an existing topic name is not charged again");
    assert_eq!(second.join("x"), Err(Reject::Busy));
    let rendered = metrics(&runtime);
    assert!(rendered.contains(&format!("kxed_topic_key_bytes {key_capacity}\n")));
    assert!(rendered.contains("kxed_topic_admission_reject_total{scope=\"key_bytes\"} 2"));

    first.leave(&long(1)).expect("leave");
    second
        .join("x")
        .expect("an emptied topic returns its key bytes");
    runtime.shutdown().await.expect("shutdown");
}
