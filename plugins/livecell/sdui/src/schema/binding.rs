#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveBinding {
    input: bool,
    change: bool,
    blur: bool,
    focus: bool,
    debounce_ms: u64,
}

impl LiveBinding {
    pub const fn new() -> Self {
        Self {
            input: false,
            change: false,
            blur: false,
            focus: false,
            debounce_ms: 150,
        }
    }

    pub const fn input() -> Self {
        Self::new().on_input()
    }

    pub const fn on_input(mut self) -> Self {
        self.input = true;
        self
    }

    pub const fn on_blur(mut self) -> Self {
        self.blur = true;
        self
    }

    pub const fn on_change(mut self) -> Self {
        self.change = true;
        self
    }

    pub const fn on_focus(mut self) -> Self {
        self.focus = true;
        self
    }

    pub const fn debounce(mut self, milliseconds: u64) -> Self {
        self.debounce_ms = milliseconds;
        self
    }

    pub(crate) fn events(&self) -> String {
        let mut events = Vec::new();
        if self.input {
            events.push("input");
        }
        if self.change {
            events.push("change");
        }
        if self.blur {
            events.push("blur");
        }
        if self.focus {
            events.push("focus");
        }
        if events.is_empty() {
            events.push("input");
        }
        events.join(",")
    }

    /// `field_live_builders!` 在外部 crate 展开时要读回 debounce，所以它必须公开。
    pub const fn debounce_ms(&self) -> u64 {
        self.debounce_ms
    }
}

impl Default for LiveBinding {
    fn default() -> Self {
        Self::new()
    }
}
