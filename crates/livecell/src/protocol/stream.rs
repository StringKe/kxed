/// `Effect::StreamInsert` 的落点：插在 `data-kxed-stream` 容器的开头或末尾。
/// `limit(n)` 让浏览器在插入后只留 n 项，从插入的另一端裁掉多出的项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamAt {
    start: bool,
    limit: Option<u32>,
}

impl StreamAt {
    pub const fn start() -> Self {
        Self {
            start: true,
            limit: None,
        }
    }

    pub const fn end() -> Self {
        Self {
            start: false,
            limit: None,
        }
    }

    /// n 为 0 时按 1 计：插入的这一项总会留下。
    pub const fn limit(self, n: u32) -> Self {
        Self {
            start: self.start,
            limit: Some(if n == 0 { 1 } else { n }),
        }
    }

    pub const fn is_start(self) -> bool {
        self.start
    }

    pub const fn max_items(self) -> Option<u32> {
        self.limit
    }

    pub(crate) const fn wire_position(self) -> &'static str {
        if self.start {
            "start"
        } else {
            "end"
        }
    }
}
