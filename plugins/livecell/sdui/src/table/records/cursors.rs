#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageCursors {
    previous: Option<String>,
    next: Option<String>,
}

impl PageCursors {
    pub fn new(previous: Option<String>, next: Option<String>) -> Self {
        Self {
            previous: previous.filter(|token| !token.is_empty()),
            next: next.filter(|token| !token.is_empty()),
        }
    }

    pub fn previous(&self) -> Option<&str> {
        self.previous.as_deref()
    }

    pub fn next(&self) -> Option<&str> {
        self.next.as_deref()
    }

    pub const fn has_previous(&self) -> bool {
        self.previous.is_some()
    }

    pub const fn has_next(&self) -> bool {
        self.next.is_some()
    }
}
