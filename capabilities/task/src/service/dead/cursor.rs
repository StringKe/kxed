use crate::identity::text_serde::Text;
use crate::storage::DeadLetterPosition;
use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

/// 死信翻页与按页重放的游标，取自上一页的 `next`，原样传给下一页的 `after`。
/// 它带着第一页定下的这一轮边界，文本形式不透明；`Serialize`、`Deserialize` 都用这段文本，能直接进出 `Query` 与 `Json`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeadLetterCursor {
    pub(super) before_unix_millis: i64,
    pub(super) position: DeadLetterPosition,
}

impl Display for DeadLetterCursor {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}.{}.{}",
            self.before_unix_millis, self.position.dead_unix_millis, self.position.id
        )
    }
}

impl FromStr for DeadLetterCursor {
    type Err = ParseDeadLetterCursorError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let mut parts = value.split('.');
        let mut next = || parts.next().ok_or(ParseDeadLetterCursorError);
        let before_unix_millis = next()?.parse().map_err(|_| ParseDeadLetterCursorError)?;
        let dead_unix_millis = next()?.parse().map_err(|_| ParseDeadLetterCursorError)?;
        let id = next()?.parse().map_err(|_| ParseDeadLetterCursorError)?;
        if parts.next().is_some() {
            return Err(ParseDeadLetterCursorError);
        }
        Ok(Self {
            before_unix_millis,
            position: DeadLetterPosition {
                dead_unix_millis,
                id,
            },
        })
    }
}

impl serde::Serialize for DeadLetterCursor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for DeadLetterCursor {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(Text::<Self>::new())
    }
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("dead-letter cursor must be the next value returned by a previous page")]
pub struct ParseDeadLetterCursorError;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TaskId;

    #[test]
    fn the_cursor_text_round_trips_through_query_and_json() {
        let cursor = DeadLetterCursor {
            before_unix_millis: 1_700_000_000_001,
            position: DeadLetterPosition {
                dead_unix_millis: 1_699_999_999_000,
                id: TaskId::from_bytes([0x5a; 16]),
            },
        };
        let text = cursor.to_string();
        assert_eq!(text.parse(), Ok(cursor));
        let json = serde_json::to_string(&cursor).unwrap();
        assert_eq!(json, format!("\"{text}\""));
        assert_eq!(
            serde_json::from_str::<DeadLetterCursor>(&json).unwrap(),
            cursor
        );
        let trailing = format!("{text}.9");
        for broken in [
            "",
            "1.2",
            "1.2.3",
            "x.2.5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a",
            trailing.as_str(),
        ] {
            assert_eq!(
                broken.parse::<DeadLetterCursor>(),
                Err(ParseDeadLetterCursorError)
            );
        }
    }
}
