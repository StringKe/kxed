mod loom_model {
    use super::super::load::{Arrival, Mailbox};
    use super::super::TopicMessage;
    use crate::sync::atomic::{AtomicUsize, Ordering};
    use loom::sync::Arc;
    use loom::thread;

    /// 认领排他：两个任务同时清空收件箱时，任一时刻只有一个握着认领，两条结果各被取走一次。
    /// 认领的 swap 改成恒真时两个任务同时进入临界区，这里的并发峰值就是 2。
    #[test]
    fn only_one_side_clears_the_mailbox_at_a_time() {
        loom::model(|| {
            let mailbox = Arc::new(Mailbox::default());
            let inside = Arc::new(AtomicUsize::new(0));
            let peak = Arc::new(AtomicUsize::new(0));
            let delivered = Arc::new(AtomicUsize::new(0));
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let mailbox = Arc::clone(&mailbox);
                    let inside = Arc::clone(&inside);
                    let peak = Arc::clone(&peak);
                    let delivered = Arc::clone(&delivered);
                    thread::spawn(move || {
                        mailbox.push(Arrival::Load(TopicMessage::new("", "load", 1.into())));
                        let mut drained = 0;
                        while mailbox.claim() {
                            let concurrent = inside.fetch_add(1, Ordering::AcqRel) + 1;
                            peak.fetch_max(concurrent, Ordering::AcqRel);
                            drained += mailbox.take().len();
                            inside.fetch_sub(1, Ordering::AcqRel);
                            if mailbox.release_and_drained() {
                                break;
                            }
                        }
                        delivered.fetch_add(drained, Ordering::AcqRel);
                    })
                })
                .collect();
            for worker in workers {
                worker.join().unwrap();
            }
            assert_eq!(peak.load(Ordering::Acquire), 1, "两个任务同时清空了收件箱");
            assert_eq!(delivered.load(Ordering::Acquire), 2);
            assert!(mailbox.is_empty());
        });
    }
}
