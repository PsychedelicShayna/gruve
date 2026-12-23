//! Checks a call's arguments against the schema the model was given, and says in one sentence
//! what is wrong. It knows the keywords that this crate's schemas use, and no others.

use serde_json::{Map, Value};

/// Removes every `null`. Some providers fill optional fields with it.
pub fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields
            .iter()
            .filter(|(_, field)| !field.is_null())
            .map(|(name, field)| (name.clone(), without_nulls(field)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(items) => items.iter().map(without_nulls).collect(),
        other => other.clone(),
    }
}

fn check_object(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let Some(fields) = value.as_object() else {
        return Err(match path {
            "" => "The arguments must be an object.".to_owned(),
            _ => format!("`{path}` must be an object."),
        });
    };
    let path_of = |name: &str| match path {
        "" => name.to_owned(),
        _ => format!("{path}.{name}"),
    };

    for name in schema["required"].as_array().into_iter().flatten() {
        let name = name.as_str().unwrap_or_default();
        if !fields.contains_key(name) {
            return Err(format!("`{}` is missing.", path_of(name)));
        }
    }

    for (name, field) in fields {
        let Some(field_schema) = schema["properties"].get(name) else {
            return Err(format!("There is no `{}`.", path_of(name)));
        };
        check(field, field_schema, &path_of(name))?;
    }

    Ok(())
}

fn check_array(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let Some(items) = value.as_array() else {
        return Err(format!("`{path}` must be a list."));
    };

    if let Some(most) = schema["maxItems"].as_u64()
        && items.len() as u64 > most
    {
        return Err(format!("`{path}` may have at most {most} entries."));
    }

    items
        .iter()
        .enumerate()
        .try_for_each(|(index, item)| check(item, &schema["items"], &format!("{path}[{index}]")))
}

fn check_string(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let Some(text) = value.as_str() else {
        return Err(format!("`{path}` must be text."));
    };

    if let Some(choices) = schema["enum"].as_array()
        && !choices.contains(value)
    {
        let choices: Vec<_> = choices.iter().filter_map(Value::as_str).collect();
        return Err(format!("`{path}` must be one of {}.", choices.join(", ")));
    }

    if let Some(most) = schema["maxLength"].as_u64()
        && text.chars().count() as u64 > most
    {
        return Err(format!("`{path}` may have at most {most} characters."));
    }

    Ok(())
}

fn check_integer(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let Some(number) = value.as_i64() else {
        return Err(format!("`{path}` must be a whole number."));
    };
    let least = schema["minimum"].as_i64().unwrap_or(i32::MIN.into());
    let most = schema["maximum"].as_i64().unwrap_or(i32::MAX.into());

    if !(least..=most).contains(&number) {
        return Err(format!("`{path}` must be from {least} to {most}."));
    }

    Ok(())
}

/// `path` names the value in the sentence, for example `steps[0].times`.
pub fn check(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    match schema["type"].as_str() {
        Some("object") => check_object(value, schema, path),
        Some("array") => check_array(value, schema, path),
        Some("string") => check_string(value, schema, path),
        Some("integer") => check_integer(value, schema, path),
        Some("boolean") if !value.is_boolean() => Err(format!("`{path}` must be true or false.")),
        _ => Ok(()),
    }
}
