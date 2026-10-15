use super::{report_error, ErrorEvent, ErrorOrigin};
use crate::{AppCtx, CallFailure, RequestContext};

impl AppCtx {
    /// 把业务自己处理掉的失败交给 `App::report_errors` 注册的 reporter，对应 Laravel 的 `report($e)`，例如上游故障后降级返回缓存值。
    /// 事件带 code、调用行与 request id，同样经过 `dont_report`、抽样与有界队列；没有 reporter 时不构造事件。
    #[track_caller]
    pub fn report<E>(&self, error: &E)
    where
        E: CallFailure + ?Sized,
    {
        let at = std::panic::Location::caller();
        report_error(|| {
            let location = format!("{}:{}:{}", at.file(), at.line(), at.column());
            ErrorEvent::new(ErrorOrigin::Reported)
                .code(Some(error.code()))
                .location(Some(&location))
                .request_id(self.request_context().map(RequestContext::request_id))
        });
    }
}
