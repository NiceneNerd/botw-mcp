//! JSON and outline rendering for BYML and AAMP documents.

use roead::aamp::{Parameter, ParameterList};
use roead::byml::Byml;
use serde_json::{Map as JsonMap, Value, json};

use crate::expr::{PKind, aamp_children, display_name};

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

pub fn binary_json(bytes: &[u8], max_bytes: usize) -> Value {
    let used = max_bytes.min(bytes.len()) / 2 * 2;
    let mut hex = String::with_capacity(used * 2);
    for byte in &bytes[..used] {
        hex.push_str(&format!("{byte:02x}"));
    }
    json!({
        "$binary": {
            "len": bytes.len(),
            "hex": hex,
            "truncated": used < bytes.len(),
        }
    })
}

pub fn byml_json(node: &Byml, max_bytes: usize) -> Value {
    match node {
        Byml::Null => Value::Null,
        Byml::Bool(value) => json!(value),
        Byml::I32(value) => json!(value),
        Byml::I64(value) => json!(value),
        Byml::U32(value) => json!(value),
        Byml::U64(value) => json!(value),
        Byml::Float(value) => json!(value),
        Byml::Double(value) => json!(value),
        Byml::String(value) => json!(value),
        Byml::BinaryData(bytes) | Byml::FileData(bytes) => binary_json(bytes, max_bytes),
        Byml::Array(items) => Value::Array(items.iter().map(|item| byml_json(item, max_bytes)).collect()),
        Byml::Map(map) => {
            let mut entries: Vec<(&str, &Byml)> =
                map.iter().map(|(key, value)| (key.as_str(), value)).collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let object = entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), byml_json(value, max_bytes)))
                .collect();
            Value::Object(object)
        }
        Byml::HashMap(map) => hash_map_json(
            map.iter().map(|(key, value)| (*key, value)),
            max_bytes,
        ),
        Byml::ValueHashMap(map) => hash_map_json(
            map.iter().map(|(key, (value, _aux))| (*key, value)),
            max_bytes,
        ),
    }
}

fn hash_map_json<'a>(
    entries: impl Iterator<Item = (u32, &'a Byml)>,
    max_bytes: usize,
) -> Value {
    let mut entries: Vec<(u32, &Byml)> = entries.collect();
    entries.sort_by_key(|(key, _)| *key);
    let object = entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), byml_json(value, max_bytes)))
        .collect();
    Value::Object(object)
}

/// Render an AAMP node. `parent_hash` drives display-name resolution, so pass
/// the hash of the node's parent (use `hash_name("param_root")` at the root).
pub fn param_json(node: PKind<'_>, parent_hash: u32, max_bytes: usize) -> Value {
    match node {
        PKind::List(list) => {
            json!({
                "objects": object_map_json(list, parent_hash, max_bytes),
                "lists": list_map_json(list, parent_hash, max_bytes),
            })
        }
        PKind::Obj(object) => object_json(object, parent_hash, max_bytes),
        PKind::Param(param) => param_value_json(param, parent_hash, max_bytes),
    }
}

fn object_json(object: &roead::aamp::ParameterObject, parent_hash: u32, max_bytes: usize) -> Value {
    let mut entries: Vec<(String, Value)> = Vec::new();
    for (index, (name, param)) in object.iter().enumerate() {
        entries.push((
            display_name(name.hash(), index, parent_hash),
            param_value_json(param, name.hash(), max_bytes),
        ));
    }
    entries.into_iter().collect()
}

fn object_map_json(list: &ParameterList, parent_hash: u32, max_bytes: usize) -> Value {
    let mut entries: Vec<(String, Value)> = Vec::new();
    for (index, (name, object)) in list.objects.iter().enumerate() {
        let display = display_name(name.hash(), index, parent_hash);
        entries.push((
            display,
            param_json(PKind::Obj(object), name.hash(), max_bytes),
        ));
    }
    entries.into_iter().collect()
}

fn list_map_json(list: &ParameterList, parent_hash: u32, max_bytes: usize) -> Value {
    let mut entries: Vec<(String, Value)> = Vec::new();
    for (index, (name, child)) in list.lists.iter().enumerate() {
        let display = display_name(name.hash(), index, parent_hash);
        entries.push((
            display,
            param_json(PKind::List(child), name.hash(), max_bytes),
        ));
    }
    entries.into_iter().collect()
}

fn param_value_json(param: &Parameter, _hash: u32, max_bytes: usize) -> Value {
    match param {
        Parameter::Bool(value) => json!(value),
        Parameter::F32(value) => json!(value),
        Parameter::I32(value) => json!(value),
        Parameter::U32(value) => json!(value),
        Parameter::String32(value) => json!(value.as_str()),
        Parameter::String64(value) => json!(value.as_str()),
        Parameter::String256(value) => json!(value.as_str()),
        Parameter::StringRef(value) => json!(value.as_str()),
        Parameter::Vec2(value) => json!({"x": value.x, "y": value.y}),
        Parameter::Vec3(value) => json!({"x": value.x, "y": value.y, "z": value.z}),
        Parameter::Vec4(value) => json!({"x": value.x, "y": value.y, "z": value.z, "t": value.t}),
        Parameter::Quat(value) => json!({"a": value.a, "b": value.b, "c": value.c, "d": value.d}),
        Parameter::Color(value) => {
            json!({"r": value.r, "g": value.g, "b": value.b, "a": value.a})
        }
        Parameter::Curve1(curves) => curves_json(&curves[..]),
        Parameter::Curve2(curves) => curves_json(&curves[..]),
        Parameter::Curve3(curves) => curves_json(&curves[..]),
        Parameter::Curve4(curves) => curves_json(&curves[..]),
        Parameter::BufferInt(values) => json!(values),
        Parameter::BufferF32(values) => json!(values),
        Parameter::BufferU32(values) => json!(values),
        Parameter::BufferBinary(bytes) => binary_json(bytes, max_bytes),
    }
}

fn curves_json(curves: &[roead::types::Curve]) -> Value {
    Value::Array(
        curves
            .iter()
            .map(|curve| {
                json!({
                    "a": curve.a,
                    "b": curve.b,
                    "values": curve.floats.to_vec(),
                })
            })
            .collect(),
    )
}

pub fn param_type_name(param: &Parameter) -> &'static str {
    match param {
        Parameter::Bool(_) => "bool",
        Parameter::F32(_) => "f32",
        Parameter::I32(_) => "i32",
        Parameter::U32(_) => "u32",
        Parameter::String32(_) => "str32",
        Parameter::String64(_) => "str64",
        Parameter::String256(_) => "str256",
        Parameter::StringRef(_) => "string",
        Parameter::Vec2(_) => "vec2",
        Parameter::Vec3(_) => "vec3",
        Parameter::Vec4(_) => "vec4",
        Parameter::Quat(_) => "quat",
        Parameter::Color(_) => "color",
        Parameter::Curve1(_) => "curve1",
        Parameter::Curve2(_) => "curve2",
        Parameter::Curve3(_) => "curve3",
        Parameter::Curve4(_) => "curve4",
        Parameter::BufferInt(_) => "buffer_int",
        Parameter::BufferF32(_) => "buffer_f32",
        Parameter::BufferU32(_) => "buffer_u32",
        Parameter::BufferBinary(_) => "buffer_binary",
    }
}

// ---------------------------------------------------------------------------
// Outlines
// ---------------------------------------------------------------------------

pub fn byml_outline(root: &Byml, depth: usize, limit: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!("/ {}\n", byml_type(root)));
    byml_outline_children(root, depth, limit, 1, &mut out);
    out
}

fn byml_outline_children(node: &Byml, depth: usize, limit: usize, level: usize, out: &mut String) {
    if depth == 0 {
        return;
    }
    let indent = "  ".repeat(level);
    match node {
        Byml::Array(items) => {
            for (index, child) in items.iter().take(limit).enumerate() {
                out.push_str(&format!("{indent}{index}: {}\n", byml_summary(child)));
                byml_outline_children(child, depth - 1, limit, level + 1, out);
            }
            if items.len() > limit {
                out.push_str(&format!("{indent}… {} more\n", items.len() - limit));
            }
        }
        Byml::Map(map) => {
            let mut entries: Vec<(&str, &Byml)> =
                map.iter().map(|(key, value)| (key.as_str(), value)).collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            for (key, child) in entries.iter().take(limit) {
                out.push_str(&format!("{indent}{key}: {}\n", byml_summary(child)));
                byml_outline_children(child, depth - 1, limit, level + 1, out);
            }
            if entries.len() > limit {
                out.push_str(&format!("{indent}… {} more\n", entries.len() - limit));
            }
        }
        Byml::HashMap(map) => {
            let mut entries: Vec<(u32, &Byml)> = map.iter().map(|(k, v)| (*k, v)).collect();
            entries.sort_by_key(|(key, _)| *key);
            for (key, child) in entries.iter().take(limit) {
                out.push_str(&format!("{indent}#{key}: {}\n", byml_summary(child)));
                byml_outline_children(child, depth - 1, limit, level + 1, out);
            }
            if entries.len() > limit {
                out.push_str(&format!("{indent}… {} more\n", entries.len() - limit));
            }
        }
        Byml::ValueHashMap(map) => {
            let mut entries: Vec<(u32, &Byml)> = map.iter().map(|(k, v)| (*k, &v.0)).collect();
            entries.sort_by_key(|(key, _)| *key);
            for (key, child) in entries.iter().take(limit) {
                out.push_str(&format!("{indent}#{key}: {}\n", byml_summary(child)));
                byml_outline_children(child, depth - 1, limit, level + 1, out);
            }
            if entries.len() > limit {
                out.push_str(&format!("{indent}… {} more\n", entries.len() - limit));
            }
        }
        _ => {}
    }
}

pub fn aamp_outline(root: &ParameterList, depth: usize, limit: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "/ list ({} objects, {} lists)\n",
        root.objects.len(),
        root.lists.len()
    ));
    let parent_hash = roead::aamp::hash_name("param_root");
    aamp_outline_children(PKind::List(root), parent_hash, depth, limit, 1, &mut out);
    out
}

fn aamp_outline_children(
    node: PKind<'_>,
    hash: u32,
    depth: usize,
    limit: usize,
    level: usize,
    out: &mut String,
) {
    if depth == 0 {
        return;
    }
    let indent = "  ".repeat(level);
    let children = aamp_children(node, hash);
    for (child_hash, name, child) in children.iter().take(limit) {
        out.push_str(&format!("{indent}{name}: {}\n", aamp_summary(*child)));
        aamp_outline_children(*child, *child_hash, depth - 1, limit, level + 1, out);
    }
    if children.len() > limit {
        out.push_str(&format!("{indent}… {} more\n", children.len() - limit));
    }
}

fn byml_type(node: &Byml) -> String {
    match node {
        Byml::Null => "null".to_owned(),
        Byml::Bool(_) => "bool".to_owned(),
        Byml::I32(_) => "int".to_owned(),
        Byml::I64(_) => "int64".to_owned(),
        Byml::U32(_) => "uint".to_owned(),
        Byml::U64(_) => "uint64".to_owned(),
        Byml::Float(_) => "float".to_owned(),
        Byml::Double(_) => "double".to_owned(),
        Byml::String(_) => "string".to_owned(),
        Byml::BinaryData(bytes) | Byml::FileData(bytes) => format!("binary[{}]", bytes.len()),
        Byml::Array(items) => format!("array[{}]", items.len()),
        Byml::Map(map) => format!("map[{}]", map.len()),
        Byml::HashMap(map) => format!("hash[{}]", map.len()),
        Byml::ValueHashMap(map) => format!("hash[{}]", map.len()),
    }
}

fn byml_summary(node: &Byml) -> String {
    match node {
        Byml::Array(_) | Byml::Map(_) | Byml::HashMap(_) | Byml::ValueHashMap(_) => byml_type(node),
        Byml::String(text) => format!("string {}", quote(text, 60)),
        Byml::BinaryData(bytes) | Byml::FileData(bytes) => format!("binary[{}]", bytes.len()),
        other => format!("{} {}", byml_type(other), byml_scalar(other)),
    }
}

fn byml_scalar(node: &Byml) -> String {
    match node {
        Byml::Null => "null".to_owned(),
        Byml::Bool(value) => value.to_string(),
        Byml::I32(value) => value.to_string(),
        Byml::I64(value) => value.to_string(),
        Byml::U32(value) => value.to_string(),
        Byml::U64(value) => value.to_string(),
        Byml::Float(value) => value.to_string(),
        Byml::Double(value) => value.to_string(),
        _ => String::new(),
    }
}

fn aamp_summary(node: PKind<'_>) -> String {
    match node {
        PKind::List(list) => format!(
            "list ({} objects, {} lists)",
            list.objects.len(),
            list.lists.len()
        ),
        PKind::Obj(object) => format!("object[{}]", object.len()),
        PKind::Param(param) => {
            let value = match param_json(PKind::Param(param), 0, 32) {
                Value::String(text) => quote(&text, 60),
                other => other.to_string(),
            };
            format!("{} {value}", param_type_name(param))
        }
    }
}

fn quote(text: &str, limit: usize) -> String {
    let mut out = String::from("\"");
    for (index, ch) in text.chars().enumerate() {
        if index >= limit {
            out.push('…');
            break;
        }
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Build a table of JSON rows from an array of maps (BYML) or a list of
/// objects (AAMP), using `columns` as keys. Empty `columns` takes the keys of
/// the first row.
pub fn table_rows(
    rows: Vec<(String, JsonMap<String, Value>)>,
    columns: &[String],
    limit: usize,
    offset: usize,
) -> Value {
    let total = rows.len();
    let columns: Vec<String> = if columns.is_empty() {
        rows.first()
            .map(|(_, row)| row.keys().cloned().collect())
            .unwrap_or_default()
    } else {
        columns.to_vec()
    };
    let mut out = Vec::new();
    for (label, row) in rows.into_iter().skip(offset).take(limit) {
        let mut cells = JsonMap::new();
        cells.insert("_key".to_owned(), json!(label));
        for column in &columns {
            let value = row.get(column).cloned().unwrap_or(Value::Null);
            cells.insert(column.clone(), value);
        }
        out.push(Value::Object(cells));
    }
    json!({
        "columns": columns,
        "total": total,
        "offset": offset,
        "truncated": offset + out.len() < total,
        "rows": out,
    })
}
