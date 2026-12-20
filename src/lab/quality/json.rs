//! Closed example schema for the JSON editing task. A duplicate key must not
//! silently make a wrong answer appear correct through last-value-wins parsing.
use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};

struct UniqueKeys;
impl<'de> Deserialize<'de> for UniqueKeys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueKeys)
    }
}
impl<'de> Visitor<'de> for UniqueKeys {
    type Value = Self;
    fn expecting(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt.write_str("JSON with unique object keys")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        let mut seen = std::collections::BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key) {
                return Err(de::Error::custom("duplicate key"));
            }
            map.next_value::<Self>()?;
        }
        Ok(self)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<Self>()?.is_some() {}
        Ok(self)
    }
    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }
}

fn same_shape(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, x)| b.get(key).is_some_and(|y| same_shape(x, y)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_shape(x, y))
        }
        (Value::Number(a), Value::Number(b)) => a.is_f64() == b.is_f64(),
        (Value::String(_), Value::String(_))
        | (Value::Bool(_), Value::Bool(_))
        | (Value::Null, Value::Null) => true,
        _ => false,
    }
}

fn parse_object(data: &Value) -> Option<Value> {
    let v = if let Some(text) = data.as_str() {
        serde_json::from_str::<Value>(text).ok()?
    } else {
        data.clone()
    };
    v.is_object().then_some(v)
}

pub(super) fn check(out: &mut Value, task: &Value, text: &str) {
    out["validator"] = json!("closed_json_example_v1");
    let actual = serde_json::from_str::<Value>(text).ok();
    out["json_valid"] = json!(actual.is_some());
    let Some(value) = actual else {
        out["passed"] = json!(false);
        return;
    };
    let unique = serde_json::from_str::<UniqueKeys>(text).is_ok();
    out["unique_keys"] = json!(unique);
    if !unique {
        out["passed"] = json!(false);
        return;
    }
    let Some(expected) = parse_object(&task["expected"]) else {
        return;
    };
    let schema = same_shape(&expected, &value);
    out["schema_valid"] = json!(schema);
    out["passed"] = json!(schema && value == expected);
    if let Some(target) = task["target"]
        .as_str()
        .filter(|k| expected.get(*k).is_some())
    {
        out["target_correct"] = json!(value.get(target) == expected.get(target));
        if let Some(mut source) = parse_object(&task["source"])
            && let Some(mut fields) = value.as_object().cloned()
            && let Some(original) = source.as_object_mut()
        {
            original.remove(target);
            fields.remove(target);
            out["unchanged"] = json!(&fields == original);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_target_and_other_fields_without_order_dependence() {
        let mut result = json!({});
        let task = json!({"target":"a","source":{"a":1,"b":["x"]},"expected":{"a":2,"b":["x"]}});
        check(&mut result, &task, r#"{"b":["x"],"a":2}"#);
        assert_eq!(result["passed"], true);
        assert_eq!(result["unchanged"], true);
        check(&mut result, &task, r#"{"a":2,"b":["y"]}"#);
        assert_eq!(result["target_correct"], true);
        assert_eq!(result["schema_valid"], true);
        assert_eq!(result["unchanged"], false);
        assert_eq!(result["passed"], false);
        check(&mut result, &task, r#"{"a":"2","b":["x"]}"#);
        assert_eq!(result["schema_valid"], false);
        assert_eq!(result["target_correct"], false);
    }

    #[test]
    fn rejects_duplicate_keys_and_invalid_values() {
        let task = json!({"expected":{"a":{"x":2}}});
        let mut result = json!({});
        check(&mut result, &task, r#"{"a":{"x":1,"\u0078":2}}"#);
        assert_eq!(result["json_valid"], true);
        assert_eq!(result["unique_keys"], false);
        assert_eq!(result["passed"], false);
        check(&mut result, &task, "not a JSON object");
        assert_eq!(result["json_valid"], false);
        assert_eq!(result["passed"], false);
    }
}
