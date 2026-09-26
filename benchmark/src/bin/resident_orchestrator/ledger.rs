//! 全局计数账本：跨全部进程的调用序列必须像单一执行者一样连续。计数回退、
//! 重复或跳号说明出现了双 owner 或陈旧实例；fence 回退或接管不涨说明新
//! owner 发不出能压过前任的 fence，外部存储无法拒绝旧 owner 的迟到写入。

use super::http::CounterReply;

pub(super) struct Ledger {
    last: u64,
    unknown: u64,
    fence: u64,
    pid: Option<u32>,
}

impl Ledger {
    pub fn new() -> Self {
        Self {
            last: 0,
            unknown: 0,
            fence: 0,
            pid: None,
        }
    }

    pub fn calls(&self) -> u64 {
        self.last
    }

    pub fn fence(&self) -> u64 {
        self.fence
    }

    /// 每次成功调用恰好加一。`unknown` 记录结果未知（504/502）的调用数，
    /// 允许后续值最多跳过这么多；除此之外任何回退、重复或跳号都是失败。
    pub fn record(&mut self, phase: &str, reply: CounterReply) -> Result<(), String> {
        let lowest = self.last + 1;
        let highest = self.last + 1 + self.unknown;
        if reply.value < lowest || reply.value > highest {
            return Err(format!(
                "{phase}: pid {} returned value {} but the ledger allows {lowest}..={highest}",
                reply.pid, reply.value
            ));
        }
        self.record_fence(phase, reply)?;
        self.unknown = 0;
        self.last = reply.value;
        Ok(())
    }

    /// 只读应答不推进计数：值只能落在已确认计数与结果未知的调用上界之间，fence 规则与写入相同。
    pub fn observe(&mut self, phase: &str, reply: CounterReply) -> Result<(), String> {
        let highest = self.last + self.unknown;
        if reply.value < self.last || reply.value > highest {
            return Err(format!(
                "{phase}: pid {} read value {} but the ledger allows {}..={highest}",
                reply.pid, reply.value, self.last
            ));
        }
        self.record_fence(phase, reply)
    }

    fn record_fence(&mut self, phase: &str, reply: CounterReply) -> Result<(), String> {
        if reply.fence < self.fence {
            return Err(format!(
                "{phase}: pid {} answered with fence {} after the ledger already saw {}",
                reply.pid, reply.fence, self.fence
            ));
        }
        if self.pid.is_some_and(|pid| pid != reply.pid) && reply.fence <= self.fence {
            return Err(format!(
                "{phase}: pid {} took over from pid {:?} without raising the fence above {}",
                reply.pid, self.pid, self.fence
            ));
        }
        self.fence = reply.fence;
        self.pid = Some(reply.pid);
        Ok(())
    }

    pub fn unknown(&mut self) {
        self.unknown += 1;
    }
}
