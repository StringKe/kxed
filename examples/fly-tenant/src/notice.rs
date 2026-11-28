//! 页面之外给登录者弹即时通知的 procedure：`ctx.livecell()?.notify(uid, ..)` 按收件人寻址，推给他已打开的全部后台页面，N>1 时经集群扇出到持有这些页面的进程；不落库，不在线时收不到。
//! 组件事件里的 `ctx.notify` 只显示在发起它的 page。

use kxed::prelude::*;

#[cfg(test)]
pub const ROUTE: &str = "/api/notice";

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct Notice {
    pub message: String,
}

/// 未登录 401 `unauthorized`；成功 204，与登录者此刻是否打开着页面无关。
#[mutation(name = "viewer.notice", post = "/api/notice", status = 204)]
pub async fn send_notice(ctx: &AppCtx, notice: Notice) -> Result<(), AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.livecell()?
        .notify(identity.uid(), ("info", notice.message))
        .await?;
    Ok(())
}
