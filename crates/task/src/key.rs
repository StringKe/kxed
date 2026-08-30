use std::fmt::{Display, Formatter};
use std::sync::Arc;

pub const MAX_TASK_KEY_BYTES: usize = 256;

macro_rules! task_key {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(Arc<str>);

        impl $name {
            pub fn new(value: impl Into<Arc<str>>) -> Result<Self, TaskKeyError> {
                let value = value.into();
                validate(&value)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Display for $name {
            fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: serde::Serializer,
            {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                Self::new(value).map_err(serde::de::Error::custom)
            }
        }
    };
}

task_key!(ChildKey);

fn validate(value: &str) -> Result<(), TaskKeyError> {
    if value.is_empty() {
        return Err(TaskKeyError::Empty);
    }
    if value.len() > MAX_TASK_KEY_BYTES {
        return Err(TaskKeyError::TooLong {
            bytes: value.len(),
            limit: MAX_TASK_KEY_BYTES,
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKeyError {
    Empty,
    TooLong { bytes: usize, limit: usize },
}

impl Display for TaskKeyError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => formatter.write_str("task key must not be empty"),
            Self::TooLong { bytes, limit } => {
                write!(formatter, "task key is {bytes} bytes; maximum is {limit}")
            }
        }
    }
}

impl std::error::Error for TaskKeyError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_reject_empty_and_oversized_values() {
        assert_eq!(ChildKey::new(""), Err(TaskKeyError::Empty));
        assert!(ChildKey::new("p").is_ok());
        assert!(ChildKey::new("x".repeat(MAX_TASK_KEY_BYTES + 1)).is_err());
        assert!(serde_json::from_str::<ChildKey>("\"\"").is_err());
    }
}
