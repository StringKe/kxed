use serde_json::{json, Value};

const MAX_CURSOR_TOKEN_BYTES: usize = 16_384;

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

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CursorToken {
    pub before: bool,
    pub position: Vec<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CursorTokenError {
    TooLarge,
    Invalid,
}

impl CursorToken {
    pub(crate) fn encode(
        before: bool,
        position: Vec<Value>,
        context: &Value,
    ) -> Result<String, CursorTokenError> {
        let token =
            json!({"v": 1, "before": before, "position": position, "context": context}).to_string();
        if token.len() > MAX_CURSOR_TOKEN_BYTES {
            return Err(CursorTokenError::TooLarge);
        }
        Ok(token)
    }

    pub(crate) fn decode(token: &str, context: &Value) -> Result<Self, CursorTokenError> {
        if token.len() > MAX_CURSOR_TOKEN_BYTES {
            return Err(CursorTokenError::Invalid);
        }
        let value: Value = serde_json::from_str(token).map_err(|_| CursorTokenError::Invalid)?;
        if value.get("v") != Some(&json!(1)) || value.get("context") != Some(context) {
            return Err(CursorTokenError::Invalid);
        }
        let before = value
            .get("before")
            .and_then(Value::as_bool)
            .ok_or(CursorTokenError::Invalid)?;
        let position = value
            .get("position")
            .and_then(Value::as_array)
            .ok_or(CursorTokenError::Invalid)?
            .clone();
        Ok(Self { before, position })
    }
}

#[cfg(test)]
mod tests {
    use super::{CursorToken, CursorTokenError, MAX_CURSOR_TOKEN_BYTES};
    use serde_json::json;

    #[test]
    fn cursor_token_round_trips_and_enforces_envelope_constraints() {
        let context = json!(["id", "", 20]);
        let position = vec![json!(42), json!("42")];
        let encoded = CursorToken::encode(true, position.clone(), &context).unwrap();
        let decoded = CursorToken::decode(&encoded, &context).unwrap();
        assert!(decoded.before);
        assert_eq!(decoded.position, position);

        assert_eq!(
            CursorToken::decode(&encoded, &json!(["other"])),
            Err(CursorTokenError::Invalid)
        );
        let wrong_version =
            json!({"v": 2, "before": false, "position": [1], "context": context}).to_string();
        assert_eq!(
            CursorToken::decode(&wrong_version, &context),
            Err(CursorTokenError::Invalid)
        );

        let oversized = vec![json!("x".repeat(MAX_CURSOR_TOKEN_BYTES))];
        assert_eq!(
            CursorToken::encode(false, oversized, &context),
            Err(CursorTokenError::TooLarge)
        );
    }
}
