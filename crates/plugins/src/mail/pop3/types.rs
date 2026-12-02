use crate::mail::InboundMail;

/// POP3 `STAT` 响应：邮箱当前邮件总封数与总字节大小。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pop3Stat {
    pub message_count: usize,
    pub total_bytes: usize,
}

/// POP3 `LIST` 条目：单封邮件序号与字节大小。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pop3MessageInfo {
    pub number: usize,
    pub size: usize,
}

/// POP3 `UIDL` 条目：单封邮件序号与服务端唯一 ID。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pop3UidlEntry {
    pub number: usize,
    pub uid: String,
}

/// `fetch_new_since` 增量拉取并解析完成的单封邮件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pop3FetchedMail {
    pub number: usize,
    pub uid: String,
    pub size: usize,
    pub mail: InboundMail,
}
