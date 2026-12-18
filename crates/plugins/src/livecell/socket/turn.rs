use std::future::Future;
use std::pin::Pin;

/// 外层持有命令，两层授权缓存只传递固定大小的引用。取消命令时必须在缓存作用域内析构。
pub(super) async fn scoped_frame<F: Future>(frame: Pin<&mut Option<F>>) -> F::Output {
    struct Frame<'a, F>(Pin<&'a mut Option<F>>);

    impl<F> Drop for Frame<'_, F> {
        fn drop(&mut self) {
            self.0.set(None);
        }
    }

    let mut frame = Frame(frame);
    frame
        .0
        .as_mut()
        .as_pin_mut()
        .expect("the frame stays present until the scope exits")
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    tokio::task_local! {
        static SESSION: u8;
        static CLOSURE: u8;
    }

    struct RecordDrop<'a>(&'a Cell<usize>);

    impl Drop for RecordDrop<'_> {
        fn drop(&mut self) {
            assert_eq!(SESSION.get(), 1);
            assert_eq!(CLOSURE.get(), 2);
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn a_completed_or_cancelled_frame_is_dropped_once_inside_both_caches() {
        for finish_at in [1, 2, 4] {
            for polls in 1..=finish_at {
                let drops = Cell::new(0);
                {
                    let mut turn = pin!(async {
                        let command = pin!(Some(async {
                            let _record = RecordDrop(&drops);
                            let mut left = finish_at;
                            std::future::poll_fn(|_| {
                                left -= 1;
                                if left == 0 {
                                    Poll::Ready(7)
                                } else {
                                    Poll::Pending
                                }
                            })
                            .await
                        }));
                        SESSION
                            .scope(1, CLOSURE.scope(2, scoped_frame(command)))
                            .await
                    });
                    for i in 1..=polls {
                        let mut cx = Context::from_waker(Waker::noop());
                        let expected = if i == finish_at {
                            Poll::Ready(7)
                        } else {
                            Poll::Pending
                        };
                        assert_eq!(turn.as_mut().poll(&mut cx), expected);
                        assert!(SESSION.try_with(|_| ()).is_err());
                        assert!(CLOSURE.try_with(|_| ()).is_err());
                    }
                    assert_eq!(drops.get(), usize::from(polls == finish_at));
                }
                assert_eq!(drops.get(), 1);
            }
        }
    }
}
