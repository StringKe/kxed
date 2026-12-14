//! 用户提交在进入应用写方法之前就被拒绝时，交给宿主留痕的描述。引擎不认识审计存储，宿主经 [`super::ProcedureRunner::denied`] 写入。

/// 一次留痕最多记下的记录标识数。
pub const MAX_DENIED_IDS: usize = 100;
/// 每个记录标识最多保留的字节数。
pub const MAX_DENIED_ID_BYTES: usize = 128;

/// 一次被拒的提交：`subject` 是资源的稳定名字，`operation` 是被拒的操作或动作名，`ids` 是浏览器提交的目标标识。
/// 标识来自浏览器，伪造的、解析不了的同样在内，构造时按 [`MAX_DENIED_IDS`] 与 [`MAX_DENIED_ID_BYTES`] 截断，`truncated` 记下截掉的个数。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeniedSubmit {
    pub subject: String,
    pub operation: String,
    pub ids: Vec<String>,
    pub truncated: usize,
}

impl DeniedSubmit {
    pub fn new(
        subject: impl Into<String>,
        operation: impl Into<String>,
        ids: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut kept = Vec::new();
        let mut truncated = 0;
        for id in ids {
            if kept.len() == MAX_DENIED_IDS {
                truncated += 1;
            } else {
                kept.push(clip(id, MAX_DENIED_ID_BYTES));
            }
        }
        Self {
            subject: subject.into(),
            operation: operation.into(),
            ids: kept,
            truncated,
        }
    }
}

/// 在不超过 `max` 字节的最后一个字符边界处截断。
fn clip(mut text: String, max: usize) -> String {
    if text.len() > max {
        let end = (0..=max)
            .rev()
            .find(|&i| text.is_char_boundary(i))
            .unwrap_or(0);
        text.truncate(end);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_supplied_ids_are_bounded_in_count_and_bytes() {
        let ids = (0..MAX_DENIED_IDS + 3).map(|index| format!("{index}"));
        let submit = DeniedSubmit::new("Order", "delete", ids);
        assert_eq!(submit.ids.len(), MAX_DENIED_IDS);
        assert_eq!(submit.truncated, 3);

        let long = "订".repeat(MAX_DENIED_ID_BYTES);
        let submit = DeniedSubmit::new("Order", "delete", [long]);
        assert!(submit.ids[0].len() <= MAX_DENIED_ID_BYTES);
        assert_eq!(submit.ids[0].len() % "订".len(), 0);
    }
}
