use std::collections::BTreeSet;

/// 一条通知要走的通道集合：`Channels::new().database().push().custom("sms")`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Channels {
    database: bool,
    push: bool,
    custom: BTreeSet<String>,
}

impl Channels {
    pub const fn new() -> Self {
        Self {
            database: false,
            push: false,
            custom: BTreeSet::new(),
        }
    }

    /// 站内信：与调用方的写入同一事务落库，之后经 `ctx.notifications(..)` 读取。
    #[must_use]
    pub const fn database(mut self) -> Self {
        self.database = true;
        self
    }

    /// 在线推送：提交后由 relay 推给收件人此刻在线的连接，离线不补发。只适用于 `Recipient::user`。
    #[must_use]
    pub const fn push(mut self) -> Self {
        self.push = true;
        self
    }

    /// 应用经 `NotifyPlugin::with_channel(name, ..)` 登记的通道：提交后由 relay 交给该通道，失败退避重试、进死信。
    /// 名字没有登记时 `notify` 返回 `InvalidRequest`。
    #[must_use]
    pub fn custom(mut self, name: impl Into<String>) -> Self {
        self.custom.insert(name.into());
        self
    }

    pub const fn has_database(&self) -> bool {
        self.database
    }

    pub const fn has_push(&self) -> bool {
        self.push
    }

    pub fn is_empty(&self) -> bool {
        !self.database && !self.push && self.custom.is_empty()
    }

    pub(crate) fn custom_names(&self) -> impl Iterator<Item = &str> {
        self.custom.iter().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::Channels;

    #[test]
    fn channels_compose_and_start_empty() {
        assert!(Channels::new().is_empty());
        let both = Channels::new().database().push();
        assert!(both.has_database() && both.has_push() && !both.is_empty());
        assert!(!Channels::new().push().has_database());
        let sms = Channels::new().custom("sms");
        assert!(!sms.is_empty() && !sms.has_push());
        assert_eq!(
            Channels::new().custom("a").custom("b"),
            Channels::new().custom("b").custom("a").custom("a")
        );
    }
}
