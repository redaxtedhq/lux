//! What's wrong with the values a user submitted, field by field.

use std::collections::BTreeMap;

use serde::Serialize;

/// Messages keyed by the field's name in the API (`"name"`, `"isEnabled"`).
/// Each message is a sentence the web app shows next to that field's input.
///
/// Serialized as a JSON object, in key order so responses are stable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct FieldErrors(BTreeMap<&'static str, String>);

impl FieldErrors {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps the first message for a field: the later checks often assume the
    /// earlier ones passed, so their messages would only add noise.
    pub fn add(&mut self, field: &'static str, message: impl Into<String>) {
        self.0.entry(field).or_insert_with(|| message.into());
    }

    pub fn get(&self, field: &str) -> Option<&str> {
        self.0.get(field).map(String::as_str)
    }

    pub fn contains(&self, field: &str) -> bool {
        self.0.contains_key(field)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `Ok(value)` if no field has an error.
    pub fn into_result<T>(self, value: T) -> Result<T, Self> {
        if self.is_empty() {
            Ok(value)
        } else {
            Err(self)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keeps_the_first_message_per_field() {
        let mut errors = FieldErrors::new();
        errors.add("name", "first");
        errors.add("name", "second");
        errors.add("path", "other");

        assert_eq!(errors.get("name"), Some("first"));
        assert_eq!(
            serde_json::to_value(&errors).unwrap(),
            serde_json::json!({ "name": "first", "path": "other" })
        );
    }

    #[test]
    fn test_into_result() {
        assert_eq!(FieldErrors::new().into_result(1), Ok(1));

        let mut errors = FieldErrors::new();
        errors.add("name", "bad");
        assert_eq!(errors.clone().into_result(1), Err(errors));
    }
}
