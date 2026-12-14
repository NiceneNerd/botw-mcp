//! Path expressions for BYML and AAMP documents.
//!
//! A path is `/`-separated. `*` (or `#`) selects every child of a container and
//! `[n]` selects an array element. BYML hash maps take decimal or `0x`-prefixed
//! CRC32 keys. AAMP paths leave out the structural `param_root`, `objects` and
//! `lists` keys, so `Weapon/Attack` addresses
//! `param_root.objects.Weapon.Attack`.

use anyhow::{Context, Result, bail};
use roead::aamp::{
    Name, Parameter, ParameterList, ParameterObject, get_default_name_table, hash_name,
};
use roead::byml::Byml;
use roead::types::FixedSafeString;

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Key(String),
    Index(usize),
    Each,
}

#[derive(Clone, Debug)]
pub struct Path {
    steps: Vec<Step>,
    raw: String,
}

impl Path {
    pub fn parse(raw: &str) -> Result<Self> {
        let raw = raw.trim();
        let body = raw.strip_prefix('/').unwrap_or(raw);
        let mut steps = Vec::new();
        if !body.is_empty() {
            for segment in body.split('/') {
                if segment.is_empty() {
                    continue;
                }
                steps.push(parse_step(segment)?);
            }
        }
        Ok(Self {
            steps,
            raw: raw.to_owned(),
        })
    }

    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub fn is_root(&self) -> bool {
        self.steps.is_empty()
    }
}

fn parse_step(segment: &str) -> Result<Step> {
    if segment == "*" || segment == "#" {
        return Ok(Step::Each);
    }
    if let Some(inner) = segment.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let inner = inner.trim();
        if inner == "*" {
            return Ok(Step::Each);
        }
        return inner
            .parse()
            .map(Step::Index)
            .with_context(|| format!("bad index {inner:?}"));
    }
    Ok(Step::Key(segment.to_owned()))
}

/// Parse a CRC32 key written in decimal or with a `0x` prefix.
pub fn parse_hash(key: &str) -> Option<u32> {
    match key.strip_prefix("0x").or_else(|| key.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => key.parse().ok(),
    }
}

fn join(prefix: &str, segment: &str) -> String {
    if prefix.is_empty() || prefix == "/" {
        format!("/{segment}")
    } else {
        format!("{prefix}/{segment}")
    }
}

// ---------------------------------------------------------------------------
// BYML
// ---------------------------------------------------------------------------

pub struct BymlHit<'a> {
    pub path: String,
    pub node: &'a Byml,
}

pub fn byml_get<'a>(root: &'a Byml, path: &Path) -> Result<Vec<BymlHit<'a>>> {
    let mut current: Vec<(String, &Byml)> = vec![("/".to_owned(), root)];
    for step in path.steps() {
        let mut next: Vec<(String, &Byml)> = Vec::new();
        for (prefix, node) in current {
            match step {
                Step::Each => {
                    for (segment, child) in byml_children(node) {
                        next.push((join(&prefix, &segment), child));
                    }
                }
                Step::Key(key) => {
                    if let Some(child) = byml_child(node, key) {
                        next.push((join(&prefix, key), child));
                    }
                }
                Step::Index(index) => {
                    if let Some(child) = byml_index(node, *index) {
                        next.push((join(&prefix, &format!("[{index}]")), child));
                    }
                }
            }
        }
        if next.is_empty() {
            bail!("no match for {:?} at {step:?}", path.raw());
        }
        current = next;
    }
    Ok(current
        .into_iter()
        .map(|(path, node)| BymlHit { path, node })
        .collect())
}

fn byml_children(node: &Byml) -> Vec<(String, &Byml)> {
    match node {
        Byml::Map(map) => {
            let mut entries: Vec<(&str, &Byml)> =
                map.iter().map(|(key, value)| (key.as_str(), value)).collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect()
        }
        Byml::HashMap(map) => {
            let mut entries: Vec<(u32, &Byml)> = map.iter().map(|(k, v)| (*k, v)).collect();
            entries.sort_by_key(|(k, _)| *k);
            entries
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect()
        }
        Byml::ValueHashMap(map) => {
            let mut entries: Vec<(u32, &Byml)> = map.iter().map(|(k, v)| (*k, &v.0)).collect();
            entries.sort_by_key(|(k, _)| *k);
            entries
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect()
        }
        Byml::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, value)| (format!("[{index}]"), value))
            .collect(),
        _ => Vec::new(),
    }
}

fn byml_child<'a>(node: &'a Byml, key: &str) -> Option<&'a Byml> {
    match node {
        Byml::Map(map) => map.get(key),
        Byml::HashMap(map) => parse_hash(key).and_then(|hash| map.get(&hash)),
        Byml::ValueHashMap(map) => parse_hash(key).and_then(|hash| map.get(&hash).map(|(v, _)| v)),
        Byml::Array(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    }
}

fn byml_index(node: &Byml, index: usize) -> Option<&Byml> {
    match node {
        Byml::Array(items) => items.get(index),
        other => byml_child(other, &index.to_string()),
    }
}

fn byml_child_mut<'a>(node: &'a mut Byml, key: &str) -> Option<&'a mut Byml> {
    match node {
        Byml::Map(map) => map.get_mut(key),
        Byml::HashMap(map) => parse_hash(key).and_then(|hash| map.get_mut(&hash)),
        Byml::ValueHashMap(map) => {
            parse_hash(key).and_then(|hash| map.get_mut(&hash).map(|(v, _)| v))
        }
        Byml::Array(items) => key.parse::<usize>().ok().and_then(|i| items.get_mut(i)),
        _ => None,
    }
}

fn byml_walk_mut<'a>(root: &'a mut Byml, steps: &[Step]) -> Result<&'a mut Byml> {
    let mut current = root;
    for step in steps {
        current = match step {
            Step::Key(key) => byml_child_mut(current, key)
                .with_context(|| format!("no such key {key:?}"))?,
            Step::Index(index) => match current {
                Byml::Array(items) => items
                    .get_mut(*index)
                    .with_context(|| format!("index {index} out of range"))?,
                other => byml_child_mut(other, &index.to_string())
                    .with_context(|| format!("index {index} does not apply"))?,
            },
            Step::Each => bail!("wildcards are only allowed when reading"),
        };
    }
    Ok(current)
}

pub fn byml_set(root: &mut Byml, path: &Path, value: Byml) -> Result<()> {
    if path.is_root() {
        *root = value;
        return Ok(());
    }
    let (last, rest) = path.steps().split_last().expect("path is not root");
    let parent = byml_walk_mut(root, rest)?;
    match last {
        Step::Key(key) => put_by_key(parent, key, value),
        Step::Index(index) => put_by_index(parent, *index, value),
        Step::Each => bail!("wildcards are only allowed when reading"),
    }
}

fn put_by_key(parent: &mut Byml, key: &str, value: Byml) -> Result<()> {
    match parent {
        Byml::Map(map) => {
            map.insert(key.into(), value);
            Ok(())
        }
        Byml::HashMap(map) => {
            let hash = parse_hash(key).with_context(|| format!("{key:?} is not a CRC32 key"))?;
            map.insert(hash, value);
            Ok(())
        }
        Byml::ValueHashMap(map) => {
            let hash = parse_hash(key).with_context(|| format!("{key:?} is not a CRC32 key"))?;
            match map.get_mut(&hash) {
                Some((slot, _)) => *slot = value,
                None => {
                    map.insert(hash, (value, 0));
                }
            }
            Ok(())
        }
        Byml::Array(items) => {
            let index: usize = key
                .parse()
                .with_context(|| format!("array index {key:?} is not a number"))?;
            let len = items.len();
            if index < len {
                items[index] = value;
                Ok(())
            } else if index == len {
                items.push(value);
                Ok(())
            } else {
                bail!("index {index} is past the end of the array (length {len})")
            }
        }
        _ => bail!("cannot set {key:?} on a scalar"),
    }
}

fn put_by_index(parent: &mut Byml, index: usize, value: Byml) -> Result<()> {
    match parent {
        Byml::Array(items) => {
            if index < items.len() {
                items[index] = value;
                Ok(())
            } else if index == items.len() {
                items.push(value);
                Ok(())
            } else {
                bail!("index {index} is past the end of the array (length {})", items.len())
            }
        }
        other => put_by_key(other, &index.to_string(), value),
    }
}

pub fn byml_remove(root: &mut Byml, path: &Path) -> Result<()> {
    let (last, rest) = path
        .steps()
        .split_last()
        .context("cannot remove the document root")?;
    let parent = byml_walk_mut(root, rest)?;
    match last {
        Step::Key(key) => match parent {
            Byml::Map(map) => {
                let found = map
                    .keys()
                    .find(|candidate| candidate.as_str() == key)
                    .cloned()
                    .with_context(|| format!("no such key {key:?}"))?;
                map.remove(&found);
            }
            Byml::HashMap(map) => {
                let hash =
                    parse_hash(key).with_context(|| format!("{key:?} is not a CRC32 key"))?;
                map.remove(&hash).with_context(|| format!("no such key {hash}"))?;
            }
            Byml::ValueHashMap(map) => {
                let hash =
                    parse_hash(key).with_context(|| format!("{key:?} is not a CRC32 key"))?;
                map.remove(&hash)
                    .with_context(|| format!("no such key {hash}"))?;
            }
            Byml::Array(items) => {
                let index: usize = key
                    .parse()
                    .with_context(|| format!("array index {key:?} is not a number"))?;
                if index >= items.len() {
                    bail!("index {index} is out of range (length {})", items.len());
                }
                items.remove(index);
            }
            _ => bail!("cannot remove {key:?} from a scalar"),
        },
        Step::Index(index) => match parent {
            Byml::Array(items) => {
                if *index >= items.len() {
                    bail!("index {index} is out of range (length {})", items.len());
                }
                items.remove(*index);
            }
            Byml::Map(map) => {
                let key = index.to_string();
                let found = map
                    .keys()
                    .find(|candidate| candidate.as_str() == key)
                    .cloned()
                    .with_context(|| format!("no such key {key}"))?;
                map.remove(&found);
            }
            _ => bail!("cannot remove index {index} from this node"),
        },
        Step::Each => bail!("wildcards are only allowed when reading"),
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// AAMP
// ---------------------------------------------------------------------------

/// A node in an AAMP document: a parameter list, an object, or a parameter.
#[derive(Clone, Copy)]
pub enum PKind<'a> {
    List(&'a ParameterList),
    Obj(&'a ParameterObject),
    Param(&'a Parameter),
}

/// Resolve a hash to a name for display, falling back to the raw hash.
pub fn display_name(hash: u32, index: usize, parent_hash: u32) -> String {
    let table = get_default_name_table();
    table
        .get_name(hash, index, parent_hash)
        .map(|name| name.to_string())
        .unwrap_or_else(|| format!("#{hash}"))
}

fn obj_children<'a>(
    object: &'a ParameterObject,
    parent_hash: u32,
    out: &mut Vec<(u32, String, PKind<'a>)>,
) {
    for (index, (name, param)) in object.iter().enumerate() {
        out.push((
            name.hash(),
            display_name(name.hash(), index, parent_hash),
            PKind::Param(param),
        ));
    }
}

fn list_children<'a>(
    list: &'a ParameterList,
    parent_hash: u32,
    out: &mut Vec<(u32, String, PKind<'a>)>,
) {
    for (index, (name, object)) in list.objects.iter().enumerate() {
        out.push((
            name.hash(),
            display_name(name.hash(), index, parent_hash),
            PKind::Obj(object),
        ));
    }
    for (index, (name, child)) in list.lists.iter().enumerate() {
        out.push((
            name.hash(),
            display_name(name.hash(), index, parent_hash),
            PKind::List(child),
        ));
    }
}

pub fn aamp_children(node: PKind<'_>, parent_hash: u32) -> Vec<(u32, String, PKind<'_>)> {
    let mut out = Vec::new();
    match node {
        PKind::List(list) => list_children(list, parent_hash, &mut out),
        PKind::Obj(object) => obj_children(object, parent_hash, &mut out),
        PKind::Param(_) => {}
    }
    out
}

fn lookup_hash<'m, V: 'm>(
    iter: impl Iterator<Item = (&'m Name, &'m V)>,
    hash: u32,
) -> Option<&'m V> {
    iter.filter(|(name, _)| name.hash() == hash)
        .map(|(_, value)| value)
        .next()
}

fn lookup_hash_mut<'m, V: 'm>(
    iter: impl Iterator<Item = (&'m Name, &'m mut V)>,
    hash: u32,
) -> Option<&'m mut V> {
    iter.filter(|(name, _)| name.hash() == hash)
        .map(|(_, value)| value)
        .next()
}

fn find_name<'m, V: 'm>(iter: impl Iterator<Item = (&'m Name, &'m V)>, hash: u32) -> Option<Name> {
    iter.filter(|(name, _)| name.hash() == hash)
        .map(|(name, _)| *name)
        .next()
}

fn pchild_hash<'a>(node: PKind<'a>, hash: u32) -> Option<PKind<'a>> {
    match node {
        PKind::List(list) => lookup_hash(list.objects.iter(), hash)
            .map(PKind::Obj)
            .or_else(|| lookup_hash(list.lists.iter(), hash).map(PKind::List)),
        PKind::Obj(object) => lookup_hash(object.iter(), hash).map(PKind::Param),
        PKind::Param(_) => None,
    }
}

/// Resolve one path segment to a node and the hash that reached it.
pub fn pchild<'a>(node: PKind<'a>, key: &str) -> Option<(PKind<'a>, u32)> {
    let direct = hash_name(key);
    if let Some(child) = pchild_hash(node, direct) {
        return Some((child, direct));
    }
    let numeric = parse_hash(key)?;
    if numeric == direct {
        return None;
    }
    pchild_hash(node, numeric).map(|child| (child, numeric))
}

fn aamp_steps(path: &Path) -> Vec<&Step> {
    let mut out = Vec::with_capacity(path.steps().len());
    for step in path.steps() {
        if let Step::Key(key) = step
            && matches!(key.as_str(), "objects" | "lists")
        {
            continue;
        }
        if let Step::Key(key) = step
            && key == "param_root"
            && out.is_empty()
        {
            continue;
        }
        out.push(step);
    }
    out
}

pub struct ParamHit<'a> {
    pub path: String,
    pub node: PKind<'a>,
    /// Hash of the last path segment: the parent hash for display names.
    pub hash: u32,
}

pub fn aamp_get<'a>(root: &'a ParameterList, path: &Path) -> Result<Vec<ParamHit<'a>>> {
    let steps = aamp_steps(path);
    let mut current: Vec<(String, PKind<'a>, u32)> =
        vec![("/".to_owned(), PKind::List(root), hash_name("param_root"))];
    for step in steps {
        let mut next: Vec<(String, PKind<'a>, u32)> = Vec::new();
        for (prefix, node, hash) in current {
            match step {
                Step::Each => {
                    for (child_hash, name, child) in aamp_children(node, hash) {
                        next.push((join(&prefix, &name), child, child_hash));
                    }
                }
                Step::Key(key) => {
                    if let Some((child, child_hash)) = pchild(node, key) {
                        next.push((join(&prefix, key), child, child_hash));
                    }
                }
                Step::Index(_) => bail!(
                    "AAMP parameters are addressed by name; use the key instead of an index"
                ),
            }
        }
        if next.is_empty() {
            bail!("no match for {:?}", path.raw());
        }
        current = next;
    }
    Ok(current
        .into_iter()
        .map(|(path, node, hash)| ParamHit { path, node, hash })
        .collect())
}

/// A writable AAMP node. Only lists and objects can hold children, and only
/// lists can be inserted into, so these two cover every edit.
pub enum PMut<'a> {
    List(&'a mut ParameterList),
    Obj(&'a mut ParameterObject),
}

fn as_kind<'b>(node: &'b PMut<'_>) -> PKind<'b> {
    match node {
        PMut::List(list) => PKind::List(list),
        PMut::Obj(object) => PKind::Obj(object),
    }
}

fn pchild_mut<'a>(node: PMut<'a>, hash: u32) -> Option<PMut<'a>> {
    match node {
        PMut::List(list) => {
            if let Some(object) = lookup_hash_mut(list.objects.iter_mut(), hash) {
                return Some(PMut::Obj(object));
            }
            lookup_hash_mut(list.lists.iter_mut(), hash).map(PMut::List)
        }
        PMut::Obj(_) => None,
    }
}

fn walk_mut<'a>(mut current: PMut<'a>, steps: &[&Step]) -> Result<PMut<'a>> {
    for step in steps {
        let key = match step {
            Step::Key(key) => key.as_str(),
            _ => bail!("AAMP paths address parameters by name"),
        };
        let (_, hash) = pchild(as_kind(&current), key)
            .with_context(|| format!("no such AAMP entry {key:?}"))?;
        current =
            pchild_mut(current, hash).with_context(|| format!("cannot descend into {key:?}"))?;
    }
    Ok(current)
}

fn split_last_step(path: &Path) -> Result<(String, Vec<&Step>)> {
    let steps = aamp_steps(path);
    let Some((last, rest)) = steps.split_last() else {
        bail!("address a parameter inside the document, not the document itself");
    };
    match last {
        Step::Key(key) => Ok((key.clone(), rest.to_vec())),
        _ => bail!("AAMP paths address parameters by name"),
    }
}

/// What an AAMP path currently points at.
pub enum Slot<'a> {
    Missing,
    Param(&'a Parameter),
    Object(&'a ParameterObject),
    List(&'a ParameterList),
}

pub fn aamp_slot<'a>(root: &'a ParameterList, path: &Path) -> Result<Slot<'a>> {
    let steps = aamp_steps(path);
    let Some((last, rest)) = steps.split_last() else {
        return Ok(Slot::List(root));
    };
    let key = match last {
        Step::Key(key) => key.as_str(),
        _ => bail!("AAMP paths address parameters by name"),
    };
    let mut current = PKind::List(root);
    for step in rest {
        let name = match step {
            Step::Key(name) => name.as_str(),
            _ => bail!("AAMP paths address parameters by name"),
        };
        current = pchild(current, name)
            .map(|(child, _)| child)
            .with_context(|| format!("no such AAMP entry {name:?}"))?;
    }
    Ok(match pchild(current, key) {
        Some((PKind::Param(param), _)) => Slot::Param(param),
        Some((PKind::Obj(object), _)) => Slot::Object(object),
        Some((PKind::List(list), _)) => Slot::List(list),
        None => Slot::Missing,
    })
}

/// The kind of container that holds the last path segment.
pub enum ParentKind {
    List,
    Obj,
}

pub fn aamp_parent_kind(root: &ParameterList, path: &Path) -> Result<ParentKind> {
    let steps = aamp_steps(path);
    let Some((_last, rest)) = steps.split_last() else {
        return Ok(ParentKind::List);
    };
    let mut current = PKind::List(root);
    for step in rest {
        let name = match step {
            Step::Key(name) => name.as_str(),
            _ => bail!("AAMP paths address parameters by name"),
        };
        current = pchild(current, name)
            .map(|(child, _)| child)
            .with_context(|| format!("no such AAMP entry {name:?}"))?;
    }
    Ok(match current {
        PKind::List(_) => ParentKind::List,
        PKind::Obj(_) => ParentKind::Obj,
        PKind::Param(_) => bail!("cannot add entries below a scalar parameter"),
    })
}

pub fn aamp_set(root: &mut ParameterList, path: &Path, value: Parameter) -> Result<()> {
    let (key, rest) = split_last_step(path)?;
    let parent = walk_mut(PMut::List(root), &rest)?;
    put_param(parent, hash_name(&key), key, value)
}

fn put_param(parent: PMut<'_>, hash: u32, key: String, value: Parameter) -> Result<()> {
    match parent {
        PMut::Obj(object) => {
            match lookup_hash_mut(object.iter_mut(), hash) {
                Some(slot) => *slot = value,
                None => object.insert(key, value),
            }
            Ok(())
        }
        PMut::List(_) => bail!("parameter lists hold objects and lists, not scalar values"),
    }
}

pub fn aamp_remove(root: &mut ParameterList, path: &Path) -> Result<()> {
    let (key, rest) = split_last_step(path)?;
    let parent = walk_mut(PMut::List(root), &rest)?;
    let (_, hash) = pchild(as_kind(&parent), &key)
        .with_context(|| format!("no such AAMP entry {key:?}"))?;
    match parent {
        PMut::Obj(object) => {
            let name = find_name(object.iter(), hash)
                .with_context(|| format!("no such AAMP entry {key:?}"))?;
            object.0.shift_remove(&name);
            Ok(())
        }
        PMut::List(list) => {
            if let Some(name) = find_name(list.objects.iter(), hash) {
                list.objects.0.shift_remove(&name);
            } else if let Some(name) = find_name(list.lists.iter(), hash) {
                list.lists.0.shift_remove(&name);
            } else {
                bail!("no such AAMP entry {key:?}");
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// Values from YAML text
// ---------------------------------------------------------------------------

/// Parse a YAML snippet as a BYML value.
pub fn parse_by_value(snippet: &str) -> Result<Byml> {
    Byml::from_text(snippet.trim())
        .with_context(|| "value is not valid BYML YAML (tags like !u, !f64, !vec3 apply)")
}

/// Parse a YAML snippet as an AAMP parameter. A small parameter document is
/// wrapped around the snippet so the ordinary AAMP reader does the work.
pub fn parse_param_value(snippet: &str) -> Result<Parameter> {
    let snippet = snippet.trim();
    let indented = snippet.replace('\n', "\n        ");
    let text = format!(
        "!io\nversion: 0\ntype: xml\nparam_root:\n  objects:\n    Value:\n      value: {indented}\n  lists: {{}}\n"
    );
    let doc = roead::aamp::ParameterIO::from_text(&text)
        .with_context(|| "value is not valid AAMP YAML (tags like !vec3, !str64 apply)")?;
    let param = doc
        .param_root
        .objects
        .get("Value")
        .and_then(|object| object.get("value"))
        .cloned()
        .context("could not read the value back out of its AAMP wrapper")?;
    Ok(param)
}

/// Keep a plain `StringRef`/`I32` value in the type the original parameter had,
/// so `doc_set` with a bare value does not silently change the AAMP field type.
pub fn coerce_param(existing: &Parameter, new: Parameter) -> Parameter {
    match (existing, new) {
        (Parameter::String32(_), Parameter::StringRef(text)) => {
            Parameter::String32(FixedSafeString::<32>::from(text.as_str()))
        }
        (Parameter::String64(_), Parameter::StringRef(text)) => {
            Parameter::String64(Box::new(FixedSafeString::<64>::from(text.as_str())))
        }
        (Parameter::String256(_), Parameter::StringRef(text)) => {
            Parameter::String256(Box::new(FixedSafeString::<256>::from(text.as_str())))
        }
        (Parameter::U32(_), Parameter::I32(value)) if value >= 0 => Parameter::U32(value as u32),
        (Parameter::F32(_), Parameter::I32(value)) => Parameter::F32(value as f32),
        (_, other) => other,
    }
}
