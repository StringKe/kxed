use crate::CommandTransport;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveBinding {
    input: bool,
    change: bool,
    blur: bool,
    focus: bool,
    enter: bool,
    debounce_ms: Option<u64>,
    throttle_ms: Option<u64>,
    transport: Option<CommandTransport>,
}

impl LiveBinding {
    pub const fn new() -> Self {
        Self {
            input: false,
            change: false,
            blur: false,
            focus: false,
            enter: false,
            debounce_ms: None,
            throttle_ms: None,
            transport: None,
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

    pub const fn debounce(mut self, delay: Duration) -> Self {
        self.debounce_ms = Some(wire_milliseconds(delay));
        self.throttle_ms = None;
        self
    }

    pub const fn on_enter(mut self) -> Self {
        self.enter = true;
        self
    }

    pub const fn throttle(mut self, interval: Duration) -> Self {
        self.throttle_ms = Some(wire_milliseconds(interval));
        self.debounce_ms = None;
        self
    }

    pub const fn via(mut self, transport: CommandTransport) -> Self {
        self.transport = Some(transport);
        self
    }

    pub const fn transport(&self) -> Option<CommandTransport> {
        self.transport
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
        if self.enter {
            events.push("enter");
        }
        if events.is_empty() {
            events.push("input");
        }
        events.join(",")
    }

    /// `field_live_builders!` 在外部 crate 展开时要读回 debounce，所以它必须公开。
    pub const fn debounce_ms(&self) -> u64 {
        match self.debounce_ms {
            Some(milliseconds) => milliseconds,
            None if self.input || !(self.change || self.blur || self.focus || self.enter) => 150,
            None => 0,
        }
    }

    pub const fn throttle_ms(&self) -> Option<u64> {
        self.throttle_ms
    }
}

impl Default for LiveBinding {
    fn default() -> Self {
        Self::new()
    }
}

/// `data-livecell-debounce` 与 `-throttle` 写整数毫秒；超出 `u64` 的时长饱和到上限。
pub(crate) const fn wire_milliseconds(duration: Duration) -> u64 {
    let milliseconds = duration.as_millis();
    if milliseconds > u64::MAX as u128 {
        u64::MAX
    } else {
        milliseconds as u64
    }
}
