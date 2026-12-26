use super::LiveTest;
use crate::{ClientKind, ConnectOutcome, RuntimeError, ServerMessage};
use serde_json::Value;

impl LiveTest<'_> {
    /// 连同攒下的字段更新一次发出多条动作调用；同一批次里的写入与调用按顺序执行。
    pub async fn batch<M: Into<String>>(
        &mut self,
        calls: impl IntoIterator<Item = (M, Vec<Value>)>,
    ) -> Result<&ServerMessage, RuntimeError> {
        let calls = calls
            .into_iter()
            .map(|(method, params)| self.component_call(&method.into(), params))
            .collect();
        self.send(calls).await
    }

    /// 只读查询：走 `Query` 命令，只带动作调用。协议不接受 `Query` 的 updates，`set` 攒下的字段更新留给之后的 `call`、`batch` 或 `sync`。
    pub async fn query(
        &mut self,
        method: &str,
        params: impl IntoIterator<Item = Value>,
    ) -> Result<&ServerMessage, RuntimeError> {
        let call = self.component_call(method, params);
        self.send_as(ClientKind::Query, method.to_owned(), vec![call])
            .await
    }

    /// 像浏览器发起站内导航那样请求 `url`，返回新页面的响应；驱动随之换到新页面。
    /// 导航命令不带 updates，当前页面攒下的字段更新随之丢弃，与浏览器换页时丢弃未发出命令的行为一致。
    pub async fn navigate(&mut self, url: &str) -> Result<&ServerMessage, RuntimeError> {
        self.pending.clear();
        self.send_as(ClientKind::Navigate, url.to_owned(), Vec::new())
            .await
    }

    /// 像浏览器那样连上页面建立推送：成功返回接收端，页面已死时返回服务端给的 `Remount` 帧。
    pub async fn connect(&mut self) -> Result<ConnectOutcome, RuntimeError> {
        let mut message = self.message(
            ClientKind::Connect,
            "connect".to_owned(),
            Vec::new(),
            Vec::new(),
        );
        message.payload["region_patch"] = true.into();
        let outcome = self.runtime.connect(message, &self.viewer).await?;
        if let ConnectOutcome::Attached(connected) = &outcome {
            self.absorb(&connected.response);
        }
        Ok(outcome)
    }

    /// 换一次重挂：带着攒下的表单快照向 `runtime` 请求按 `target` 重建，返回新页面的驱动；
    /// 快照只在重建成功后清空，失败时留在原地供浏览器重试。
    pub async fn remount_on<'b>(
        &mut self,
        runtime: &'b crate::LivecellRuntime,
        target: &str,
    ) -> Result<LiveTest<'b>, RuntimeError> {
        let mut message = self.message(
            ClientKind::Remount,
            target.to_owned(),
            self.pending.clone(),
            Vec::new(),
        );
        if let Some(proof) = self.recovery_proof() {
            message.payload[crate::runtime::recovery::PAYLOAD_KEY] = proof.into();
        }
        let remounting = Box::pin(runtime.remount(message, &self.viewer, Some(&self.session)));
        let remounted = crate::with_region_patch_cap(true, remounting).await?;
        self.pending.clear();
        let mut page = LiveTest {
            runtime,
            viewer: self.viewer.clone(),
            page: self.page.clone(),
            connection: self.connection.clone(),
            csrf: self.csrf.clone(),
            session: remounted.session,
            guard: self.guard.clone(),
            revision: self.revision,
            html: self.html.clone(),
            pending: Vec::new(),
            last: None,
            sent: None,
            events: 0,
            restored: remounted.restored,
        };
        page.absorb(&remounted.response);
        page.last = Some(remounted.response);
        Ok(page)
    }

    fn recovery_proof(&self) -> Option<&str> {
        let (_, attribute) = self.html.split_once(" data-livecell-recovery-proof=\"")?;
        let (proof, _) = attribute.split_once('"')?;
        Some(proof)
    }

    #[cfg(all(test, feature = "fly"))]
    pub(crate) fn replace_recovery_proof(&mut self, replacement: &str) {
        let proof = self.recovery_proof().expect("page issues a recovery proof");
        self.html = self.html.replacen(proof, replacement, 1);
    }

    /// 协议的 `Query` 与 `Navigate` 不接受 updates，浏览器这两条命令也发空的；`pending` 的去留由调用方决定。
    async fn send_as(
        &mut self,
        kind: ClientKind,
        target: String,
        calls: Vec<crate::ComponentCall>,
    ) -> Result<&ServerMessage, RuntimeError> {
        let message = self.message(kind, target, Vec::new(), calls);
        self.sent = Some(message.clone());
        self.deliver(message).await
    }
}
