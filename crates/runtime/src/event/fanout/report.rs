use crate::event::{EventOn, EventOnOutcome};
use kxed_core::report::{report_error, ErrorEvent, ErrorOrigin};

/// 订阅者返回 `Err` 时上报一次，durable 订阅者的每次失败投递各报一次；panic 由 `catch_handler_panic` 按 `event` surface 上报。
/// message 由业务填写，可能含用户数据，事件只带 Event 名与订阅者名。
pub(crate) fn report_failure(handler: &EventOn, outcome: &EventOnOutcome) {
    if matches!(outcome, EventOnOutcome::Failed { .. }) {
        report_error(|| {
            ErrorEvent::new(ErrorOrigin::Event {
                name: handler.event.to_owned(),
                handler: handler.handler.to_owned(),
            })
        });
    }
}
