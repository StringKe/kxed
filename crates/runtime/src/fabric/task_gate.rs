#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskAdmissionGates(u8);

impl TaskAdmissionGates {
    pub const CLOSED: Self = Self(0);
    pub const EXTERNAL_ROOT: Self = Self(1);
    pub const INTERNAL_WORK: Self = Self(2);
    pub const OPEN: Self = Self(Self::EXTERNAL_ROOT.0 | Self::INTERNAL_WORK.0);

    pub const fn from_bits(bits: u8) -> Option<Self> {
        if bits & !Self::OPEN.0 == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn contains(self, required: Self) -> bool {
        self.0 & required.0 == required.0
    }
}

impl Default for TaskAdmissionGates {
    fn default() -> Self {
        Self::OPEN
    }
}
