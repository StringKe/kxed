use std::fmt::{Display, Formatter};
use std::str::FromStr;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct TaskId([u8; 16]);

impl TaskId {
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl Display for TaskId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for TaskId {
    type Err = ParseTaskIdError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.len() != 32 || !value.is_ascii() {
            return Err(ParseTaskIdError);
        }
        let mut bytes = [0_u8; 16];
        for (offset, byte) in bytes.iter_mut().enumerate() {
            let start = offset * 2;
            *byte =
                u8::from_str_radix(&value[start..start + 2], 16).map_err(|_| ParseTaskIdError)?;
        }
        Ok(Self(bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseTaskIdError;

impl Display for ParseTaskIdError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("TaskId must be exactly 32 hexadecimal ASCII characters")
    }
}

impl std::error::Error for ParseTaskIdError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_id_round_trips_without_exposing_runtime_identity() {
        let id = TaskId::from_bytes([0x5a; 16]);
        let rendered = id.to_string();
        assert_eq!(rendered.len(), 32);
        assert_eq!(rendered.parse(), Ok(id));
        assert!("5a".parse::<TaskId>().is_err());
        assert!("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"
            .parse::<TaskId>()
            .is_err());
    }
}
