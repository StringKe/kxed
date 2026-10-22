use super::merge;
use kxed_task::{QueueState, TaskBacklog};

/// 积压按声明所在的队列合计，没有声明认领的名字不计入；声明了却不在队列状态里的队列补一行。
#[test]
fn backlog_is_summed_per_queue_of_the_declaration() {
    let counts = |name: &str, queued: u64, waiting_children: u64| TaskBacklog {
        name: name.to_owned(),
        queued,
        waiting_children,
        unfinished: queued + waiting_children,
        ..TaskBacklog::default()
    };
    let queue_of = |name: &str| match name {
        "mail.send" | "mail.digest" => Some("mail"),
        "report" => Some("reports"),
        _ => None,
    };
    let states = Vec::<QueueState>::new();
    let backlog = vec![
        counts("mail.send", 3, 0),
        counts("mail.digest", 1, 2),
        counts("report", 4, 0),
        counts("renamed.long.ago", 9, 0),
    ];
    let queues = merge(states, backlog, queue_of);
    let summary: Vec<(&str, u64, u64)> = queues
        .iter()
        .map(|queue| (queue.name.as_str(), queue.queued, queue.waiting))
        .collect();
    assert_eq!(summary, [("mail", 4, 2), ("reports", 4, 0)]);
    assert_eq!(queues[0].unfinished(), 6);
}
