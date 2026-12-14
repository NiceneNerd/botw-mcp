//! The MCP tool surface.

use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result, bail};
use botw_utils::hashes::{Platform, StockHashTable};
use msyt::model::Content;
use rmcp::{
    Json, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use roead::{Endian, aamp::{get_default_name_table, ParameterList}, byml::Byml, sarc::Sarc};
use rstb::calc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map as JsonMap, Value, json};

use crate::{
    config::Config,
    doc::{Doc, DocKind, encode_text, format_from_ext, save_payload, sniff_text},
    expr::{
        self, PKind, Path, coerce_param, parse_by_value, parse_param_value,
    },
    render,
    resolve::{Store, expand_path},
    sarc,
    sniff::{Format, is_yaz0, sarc_offset},
};

/// Tools report failures in-band (`isError`) so the message reaches the model;
/// `{:#}` prints anyhow's whole cause chain.
type ToolResult = std::result::Result<Json<Value>, CallToolResult>;

fn fail(error: impl std::fmt::Display) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(format!("{error:#}"))])
}

/// Inside tool methods the error type is a tool result, not `anyhow::Error`.
macro_rules! tool_bail {
    ($($arg:tt)*) => {
        return Err(fail(format!($($arg)*)))
    };
}

/// Above this size `info` reports the stock verdict as unknown rather than
/// reading and hashing the whole file.
const STOCK_HASH_LIMIT: usize = 128 * 1024 * 1024;

static SWITCH_STOCK: LazyLock<Vec<&'static str>> =
    LazyLock::new(|| StockHashTable::new(Platform::Switch).list_stock_files());
static WIIU_STOCK: LazyLock<Vec<&'static str>> =
    LazyLock::new(|| StockHashTable::new(Platform::WiiU).list_stock_files());

/// `None` takes the server-wide default, which is Switch unless the CLI said
/// otherwise.
fn platform_of(name: Option<&str>, default: Platform) -> Result<Platform> {
    match name {
        None => Ok(default),
        Some(name) => match name.to_ascii_lowercase().as_str() {
            "switch" | "nx" => Ok(Platform::Switch),
            "wiiu" | "wii u" | "wii_u" => Ok(Platform::WiiU),
            other => bail!("unknown platform {other:?}: use \"switch\" or \"wiiu\""),
        },
    }
}

fn stock_files(platform: Platform) -> &'static [&'static str] {
    match platform {
        Platform::Switch => &SWITCH_STOCK,
        Platform::WiiU => &WIIU_STOCK,
    }
}

fn endian_name(endian: Endian) -> &'static str {
    match endian {
        Endian::Big => "big",
        Endian::Little => "little",
    }
}

fn parse_endian(name: Option<&str>) -> Result<Endian> {
    match name.map(|name| name.to_ascii_lowercase()) {
        None => Ok(Endian::Little),
        Some(name) if name == "little" || name == "le" || name == "switch" => Ok(Endian::Little),
        Some(name) if name == "big" || name == "be" || name == "wiiu" => Ok(Endian::Big),
        Some(other) => bail!("unknown endianness {other:?}: use \"little\" or \"big\""),
    }
}

fn parse_encoding(name: Option<&str>) -> Result<msbt::Encoding> {
    match name.map(|name| name.to_ascii_lowercase()) {
        None => Ok(msbt::Encoding::Utf8),
        Some(name) if name == "utf8" || name == "utf-8" => Ok(msbt::Encoding::Utf8),
        Some(name) if name == "utf16" || name == "utf-16" => Ok(msbt::Encoding::Utf16),
        Some(other) => bail!("unknown text encoding {other:?}: use \"utf8\" or \"utf16\""),
    }
}

fn ext_of(path: &str) -> Option<&str> {
    let outer = path.split("//").next().unwrap_or(path);
    let name = outer.rsplit('/').next()?;
    let (_, ext) = name.rsplit_once('.')?;
    Some(ext)
}

fn parse_format(name: &str) -> Result<Format> {
    match name.to_ascii_lowercase().as_str() {
        "byml" | "byaml" | "byml-v2" => Ok(Format::Byml),
        "aamp" | "bxml" => Ok(Format::Aamp),
        "msbt" | "msyt" => Ok(Format::Msbt),
        "rstb" | "rsizetable" => Ok(Format::Rstb),
        "sarc" | "pack" => Ok(Format::Sarc),
        other => bail!("unknown format {other:?}: use byml, aamp, msbt, rstb or sarc"),
    }
}

fn paginate(limit: Option<usize>, offset: Option<usize>, max: usize) -> (usize, usize) {
    let limit = limit.unwrap_or(max).min(10_000);
    let offset = offset.unwrap_or(0);
    (limit, offset)
}

#[derive(Clone)]
pub struct Botw {
    store: Arc<Store>,
    #[expect(dead_code, reason = "the tool_handler macro calls through this router")]
    tool_router: ToolRouter<Self>,
}

// ---------------------------------------------------------------------------
// Arguments
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InfoArgs {
    /// File path or canonical resource path (SARC members use `//`, e.g.
    /// `Pack/TitleBG.pack//Actor/Foo.sbactorpack`).
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SarcListArgs {
    /// A SARC archive, either a file or a member of another archive.
    pub path: String,
    /// Only members whose name contains this text (case-insensitive).
    pub inner: Option<String>,
    /// Maximum rows to return.
    pub limit: Option<usize>,
    /// Rows to skip.
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FindArgs {
    /// Glob pattern matched against canonical stock resource paths. Plain text
    /// is wrapped in `*…*`, and matching ignores case.
    pub pattern: String,
    /// Restrict results to files present in this layer: base, update or dlc.
    pub layer: Option<String>,
    /// Stock hash table to search: switch (default) or wiiu.
    pub platform: Option<String>,
    /// Maximum rows to return.
    pub limit: Option<usize>,
    /// Rows to skip.
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IsStockArgs {
    /// Top-level file path or canonical resource path (not a SARC member).
    pub path: String,
    /// Stock hash table to compare against: switch (default) or wiiu.
    pub platform: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OutlineArgs {
    /// BYML or AAMP document.
    pub path: String,
    /// How many levels of children to show (default 2, max 8).
    pub depth: Option<usize>,
    /// Maximum children shown per container (default 40).
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetArgs {
    /// Document to read.
    pub path: String,
    /// Document path: `/`-separated keys, `*` for every child, `[n]` for an
    /// array index. AAMP paths skip `param_root`/`objects`/`lists`.
    pub query: String,
    /// Byte budget for binary previews and huge values.
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchArgs {
    /// Document to search.
    pub path: String,
    /// Text to look for (case-insensitive).
    pub pattern: String,
    /// Match keys (default true).
    pub keys: Option<bool>,
    /// Match scalar values (default true).
    pub values: Option<bool>,
    /// Maximum hits (default 40).
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TableArgs {
    /// Document to read.
    pub path: String,
    /// Path to an array of maps (BYML) or a parameter list/object (AAMP).
    pub query: String,
    /// Columns to keep; empty takes the first row's keys.
    pub columns: Option<Vec<String>>,
    /// Maximum rows (default 40).
    pub limit: Option<usize>,
    /// Rows to skip.
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AampNamesArgs {
    /// CRC32 hashes, in decimal or with a `0x` prefix.
    pub hashes: Vec<String>,
    /// Index of the name in its parent (for numbered names like `AI_35`).
    pub index: Option<usize>,
    /// CRC32 hash of the parent structure.
    pub parent_hash: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConvertArgs {
    /// Source file: a binary document, or a YAML/JSON file when `to` is
    /// `binary`.
    pub path: String,
    /// Destination format kind: `yaml` or `binary`.
    pub to: String,
    /// Where to write the result.
    pub output: String,
    /// Force the document format: byml, aamp, msbt or rstb. Inferred from the
    /// file extension or the text when omitted.
    pub format: Option<String>,
    /// BYML version to write (2-4); the source version is kept when omitted.
    pub version: Option<u16>,
    /// Endianness for text sources: little (default) or big. A binary
    /// document keeps the byte order it was read with.
    pub endian: Option<String>,
    /// MSBT text encoding: utf8 (default) or utf16.
    pub encoding: Option<String>,
    /// `auto` (keep the source's compression), `yaz0` or `none`.
    pub compression: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExtractArgs {
    /// SARC archive to extract from.
    pub path: String,
    /// Directory to write members into.
    pub output_dir: String,
    /// Only members whose name contains this text (case-insensitive).
    pub inner: Option<String>,
    /// Decompress Yaz0 members and drop the `s` prefix from their names
    /// (default false).
    pub decompress: Option<bool>,
    /// Maximum members to extract (default all).
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SarcWriteArgs {
    /// SARC archive file to update.
    pub path: String,
    /// Member name inside the archive. Existing members keep their
    /// compression; new names get the archive's usual leading slash.
    pub member: String,
    /// File whose bytes become the member content.
    pub data_path: String,
    /// Where to write the rebuilt archive.
    pub output: Option<String>,
    /// `auto` (follow the existing member or the `s` extension), `yaz0` or
    /// `none`.
    pub compress: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetArgs {
    /// Document to edit.
    pub path: String,
    /// Document path to the key to replace.
    pub target: String,
    /// Replacement value as roead YAML (`!u 5`, `!vec3 [1, 2, 3]`,
    /// `!str64 Foo`, `3.5`, `true`, …).
    pub value: String,
    /// Where to write the edited document. Required the first time; later
    /// edits of a file this session wrote may omit it.
    pub output: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveArgs {
    /// Document to edit.
    pub path: String,
    /// Document path to the key to remove.
    pub target: String,
    /// Where to write the edited document.
    pub output: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MsytListArgs {
    /// MSBT message archive.
    pub path: String,
    /// Only labels containing this text (case-insensitive).
    pub pattern: Option<String>,
    /// Maximum rows (default 40).
    pub limit: Option<usize>,
    /// Rows to skip.
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MsytGetArgs {
    /// MSBT message archive.
    pub path: String,
    /// Message label.
    pub label: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MsytSetArgs {
    /// MSBT message archive.
    pub path: String,
    /// Message label.
    pub label: String,
    /// Plain replacement text (one text run).
    pub text: Option<String>,
    /// Replacement contents as JSON, in the shape `msyt_get` returns
    /// (a list of `{"text": …}` / `{"control": …}` items).
    pub contents: Option<Value>,
    /// Set the attribute string. Empty clears it.
    pub attributes: Option<String>,
    /// Create the label when it does not exist.
    pub create: Option<bool>,
    /// Where to write the edited archive.
    pub output: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RstbGetArgs {
    /// Resource size table (usually `System/Resource/ResourceSizeTable.product.srsizetable`).
    pub path: String,
    /// Resource name, without the Yaz0 `s` prefix.
    pub name: Option<String>,
    /// CRC32 key instead of a name.
    pub hash: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RstbSetArgs {
    /// Resource size table to edit.
    pub path: String,
    /// Resource name, without the Yaz0 `s` prefix.
    pub name: String,
    /// File whose size estimate should be recorded.
    pub data_path: String,
    /// Endianness of the estimate: little (Switch, default) or big (Wii U).
    pub endian: Option<String>,
    /// Where to write the edited table.
    pub output: Option<String>,
}

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

impl Botw {
    pub fn new(cfg: Config) -> Self {
        Self {
            store: Arc::new(Store::new(cfg)),
            tool_router: Self::tool_router(),
        }
    }
}

#[tool_router]
impl Botw {
    #[tool(
        description = "Summarize a file: format, endianness, BYML version, type of root, \
                       sizes, Yaz0/SARC layers, and whether it matches the stock game. Use this \
                       first on an unfamiliar path."
    )]
    async fn info(&self, Parameters(args): Parameters<InfoArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let mut out = json!({
            "path": args.path,
            "file": opened.fs_path,
            "canonical": opened.canonical,
            "layer": opened.layer.map(|layer| layer.name()),
            "format": opened.format.name(),
            "endian": opened.endian.map(endian_name),
            "yaz0": opened.outer_compressed,
            "size": opened.original_len,
            "payload_size": opened.bytes.len(),
            "layers": opened.layers,
        });

        let mut extra = JsonMap::new();
        match opened.format {
            Format::Sarc => {
                let (_, _, members) = sarc::list_members(&opened.bytes).map_err(fail)?;
                extra.insert("members".to_owned(), json!(members.len()));
                if let Ok(sarc) = Sarc::new(opened.bytes.as_slice()) {
                    extra.insert("sarc_endian".to_owned(), json!(endian_name(sarc.endian())));
                }
            }
            Format::Byml => {
                if let Some(version) = opened.byml_version {
                    extra.insert("byml_version".to_owned(), json!(version));
                }
                if let Ok(doc) = Doc::load(&opened)
                    && let DocKind::Byml { root, .. } = &doc.kind
                {
                    extra.insert(
                        "root".to_owned(),
                        json!({
                            "kind": byml_root_kind(root),
                            "entries": byml_root_len(root),
                        }),
                    );
                }
            }
            Format::Aamp => {
                if let Ok(doc) = Doc::load(&opened)
                    && let DocKind::Aamp(root) = &doc.kind
                {
                    extra.insert(
                        "root".to_owned(),
                        json!({
                            "objects": root.param_root.objects.len(),
                            "lists": root.param_root.lists.len(),
                            "type": root.data_type,
                            "version": root.version,
                        }),
                    );
                }
            }
            Format::Msbt => {
                if let Ok(doc) = Doc::load(&opened)
                    && let DocKind::Msyt { doc, .. } = &doc.kind
                {
                    extra.insert("messages".to_owned(), json!(doc.entries.len()));
                }
            }
            Format::Rstb => {
                if let Ok(doc) = Doc::load(&opened)
                    && let DocKind::Rstb(table) = &doc.kind
                {
                    extra.insert("entries".to_owned(), json!(table.len()));
                    extra.insert("endian".to_owned(), json!(endian_name(doc.endian)));
                }
            }
            Format::Binary => {
                if let Some(error) = &opened.parse_error {
                    extra.insert("parse_error".to_owned(), json!(error));
                } else {
                    extra.insert(
                        "head_hex".to_owned(),
                        json!(hex_prefix(opened.bytes.as_slice(), 32)),
                    );
                }
            }
        }
        for (key, value) in extra {
            out[key] = value;
        }

        if let Some(canonical) = &opened.canonical
            && !args.path.contains("//")
        {
            let platform = platform_of(None, self.store.cfg.platform).map_err(fail)?;
            let table = StockHashTable::new(platform);
            let exists = !table.is_file_new(canonical);
            // Hashing a gigabyte pack to answer "is it vanilla" is not worth it.
            let modded = if opened.original_len > STOCK_HASH_LIMIT {
                Value::Null
            } else {
                let raw = self.store.read_file(&opened.fs_path).map_err(fail)?;
                json!(table.is_file_modded(canonical, raw.as_slice(), true))
            };
            out["stock"] = json!({
                "platform": platform.to_string(),
                "exists": exists,
                "modded": modded,
            });
        }
        Ok(Json(out))
    }

    #[tool(
        description = "List the members of a SARC archive (.pack, .sarc, .sbactorpack, \
                       .sbeventpack, …) with their stored sizes and whether each is Yaz0 \
                       compressed."
    )]
    async fn sarc_list(&self, Parameters(args): Parameters<SarcListArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let (endian, prefix, members) = sarc::list_members(&opened.bytes).map_err(fail)?;
        let filter = args.inner.as_deref().map(|value| value.to_lowercase());
        let mut rows: Vec<(String, usize, bool)> = members
            .into_iter()
            .filter(|(name, _, _)| match &filter {
                Some(filter) => name.to_lowercase().contains(filter),
                None => true,
            })
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let total = rows.len();
        let (limit, offset) = paginate(args.limit, args.offset, self.store.cfg.max_items);
        let shown: Vec<Value> = rows
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(name, size, compressed)| {
                json!({"name": name, "size": size, "yaz0": compressed})
            })
            .collect();
        Ok(Json(json!({
            "path": args.path,
            "endian": endian_name(endian),
            "prefix_bytes": prefix,
            "total": total,
            "offset": offset,
            "truncated": offset + shown.len() < total,
            "members": shown,
        })))
    }

    #[tool(
        description = "Search the stock BOTW resource list for canonical paths (e.g. \
                       `Actor/Pack/*.sbactorpack`, `Map/MainField/A-1/*`) and report which \
                       configured dump layer supplies each one."
    )]
    async fn find(&self, Parameters(args): Parameters<FindArgs>) -> ToolResult {
        let platform = platform_of(args.platform.as_deref(), self.store.cfg.platform).map_err(fail)?;
        let layer_filter = match args.layer.as_deref() {
            None => None,
            Some(layer) => Some(match layer.to_ascii_lowercase().as_str() {
                "base" => crate::config::Layer::Base,
                "update" => crate::config::Layer::Update,
                "dlc" | "aoc" => crate::config::Layer::Dlc,
                other => tool_bail!("unknown layer {other:?}: use base, update or dlc"),
            }),
        };
        let raw_pattern = args.pattern.trim();
        let pattern = if raw_pattern.contains('*') || raw_pattern.contains('?') {
            raw_pattern.to_lowercase()
        } else {
            format!("*{}*", raw_pattern.to_lowercase())
        };
        let glob = glob::Pattern::new(&pattern).map_err(fail)?;

        // Resolving a path costs a few stat calls, so only pay it when a layer
        // filter needs the answer, or for the rows actually being returned.
        let mut rows: Vec<(&'static str, Option<crate::resolve::Resolved>)> = Vec::new();
        for path in stock_files(platform) {
            if !glob.matches(&path.to_lowercase()) {
                continue;
            }
            let located = match layer_filter {
                Some(_) => self.store.locate(path),
                None => None,
            };
            if layer_filter.is_some()
                && located.as_ref().and_then(|found| found.layer) != layer_filter
            {
                continue;
            }
            rows.push((path, located));
        }
        let total = rows.len();
        let (limit, offset) = paginate(args.limit, args.offset, self.store.cfg.max_items);
        let shown: Vec<Value> = rows
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(path, located)| {
                let located = located.or_else(|| self.store.locate(path));
                match located {
                    Some(found) => json!({
                        "path": path,
                        "layer": found.layer.map(|layer| layer.name()),
                        "file": found.path,
                    }),
                    None => json!({"path": path, "layer": Value::Null, "file": Value::Null}),
                }
            })
            .collect();
        Ok(Json(json!({
            "platform": platform.to_string(),
            "pattern": pattern,
            "total": total,
            "offset": offset,
            "truncated": offset + shown.len() < total,
            "files": shown,
        })))
    }

    #[tool(
        description = "Compare a top-level file against the stock hash table to answer \
                       \"is this vanilla, modded, or a new file?\"."
    )]
    async fn is_stock(&self, Parameters(args): Parameters<IsStockArgs>) -> ToolResult {
        if args.path.contains("//") {
            tool_bail!("is_stock works on top-level files, not SARC members");
        }
        let opened = self.store.open(&args.path).map_err(fail)?;
        let canonical = opened
            .canonical
            .clone()
            .or_else(|| {
                self.store
                    .canonical_of(&opened.fs_path)
            })
            .context("could not work out the canonical resource path")
            .map_err(fail)?;
        let platform = platform_of(args.platform.as_deref(), self.store.cfg.platform).map_err(fail)?;
        let table = StockHashTable::new(platform);
        let new = table.is_file_new(&canonical);
        let modded = if opened.original_len > STOCK_HASH_LIMIT {
            tool_bail!(
                "{} is {} bytes; hashing it against the stock table would take too long",
                args.path,
                opened.original_len
            );
        } else {
            let raw = self.store.read_file(&opened.fs_path).map_err(fail)?;
            table.is_file_modded(&canonical, raw.as_slice(), true)
        };
        Ok(Json(json!({
            "path": args.path,
            "canonical": canonical,
            "platform": platform.to_string(),
            "stock_file": !new,
            "modded": modded,
            "verdict": if new { "new" } else if modded { "modified" } else { "vanilla" },
        })))
    }

    #[tool(
        description = "Show a document's structure as an indented outline: keys, types and \
                       sizes. Works on BYML and AAMP; use doc_get to read a value."
    )]
    async fn doc_outline(&self, Parameters(args): Parameters<OutlineArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let doc = Doc::load(&opened).map_err(fail)?;
        let depth = args.depth.unwrap_or(2).min(8);
        let limit = args.limit.unwrap_or(40).min(500);
        let outline = match &doc.kind {
            DocKind::Byml { root, .. } => render::byml_outline(root, depth, limit),
            DocKind::Aamp(root) => render::aamp_outline(&root.param_root, depth, limit),
            DocKind::Msyt { .. } => {
                tool_bail!("outline does not apply to message archives; use msyt_list")
            }
            DocKind::Rstb(table) => {
                tool_bail!("outline does not apply to size tables ({} entries); use rstb_get", table.len())
            }
        };
        Ok(Json(json!({
            "path": args.path,
            "format": doc.format().name(),
            "outline": outline,
        })))
    }

    #[tool(
        description = "Read one part of a document. Paths use `/` separated keys, `*` for \
                       every child and `[n]` for array indices; AAMP paths skip \
                       param_root/objects/lists. Returns JSON with every match."
    )]
    async fn doc_get(&self, Parameters(args): Parameters<GetArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let doc = Doc::load(&opened).map_err(fail)?;
        let path = Path::parse(&args.query).map_err(fail)?;
        let max_bytes = args.max_bytes.unwrap_or(self.store.cfg.max_value_bytes);
        let matches = match &doc.kind {
            DocKind::Byml { root, .. } => {
                let hits = expr::byml_get(root, &path).map_err(fail)?;
                hits.into_iter()
                    .map(|hit| {
                        json!({
                            "path": hit.path,
                            "value": render::byml_json(hit.node, max_bytes),
                        })
                    })
                    .collect::<Vec<_>>()
            }
            DocKind::Aamp(root) => {
                let hits = expr::aamp_get(&root.param_root, &path).map_err(fail)?;
                hits.into_iter()
                    .map(|hit| {
                        json!({
                            "path": hit.path,
                            "value": render::param_json(hit.node, hit.hash, max_bytes),
                        })
                    })
                    .collect::<Vec<_>>()
            }
            _ => tool_bail!("doc_get works on BYML and AAMP documents"),
        };
        let total = matches.len();
        let budget = args
            .max_bytes
            .map(|bytes| bytes.saturating_mul(8))
            .unwrap_or(self.store.cfg.max_value_bytes.saturating_mul(8))
            .max(16_384);
        let (matches, notes, truncated) = fit_matches(matches, budget);
        let mut out = json!({
            "path": args.path,
            "query": args.query,
            "count": total,
            "matches": matches,
        });
        if truncated {
            out["truncated"] = json!(true);
        }
        if !notes.is_empty() {
            out["note"] = json!(notes.join(" "));
        }
        Ok(Json(out))
    }

    #[tool(
        description = "Search keys and scalar values in a BYML or AAMP document \
                       (case-insensitive), returning document paths you can pass to doc_get."
    )]
    async fn doc_search(&self, Parameters(args): Parameters<SearchArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let doc = Doc::load(&opened).map_err(fail)?;
        let value = match &doc.kind {
            DocKind::Byml { root, .. } => render::byml_json(root, 0),
            DocKind::Aamp(root) => render::param_json(
                PKind::List(&root.param_root),
                roead::aamp::hash_name("param_root"),
                0,
            ),
            _ => tool_bail!("doc_search works on BYML and AAMP documents"),
        };
        let needle = args.pattern.to_lowercase();
        let want_keys = args.keys.unwrap_or(true);
        let want_values = args.values.unwrap_or(true);
        let limit = args.limit.unwrap_or(40).min(1000);
        let mut hits = Vec::new();
        search_value(&value, "", &needle, want_keys, want_values, limit, &mut hits);
        Ok(Json(json!({
            "path": args.path,
            "pattern": args.pattern,
            "count": hits.len(),
            "truncated": hits.len() >= limit,
            "hits": hits,
        })))
    }

    #[tool(
        description = "Render a collection as a table: an array of maps in BYML, a parameter \
                       list (rows are its objects) or an object (rows are its parameters). \
                       Pick `columns` to keep the output small."
    )]
    async fn doc_table(&self, Parameters(args): Parameters<TableArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let doc = Doc::load(&opened).map_err(fail)?;
        let path = Path::parse(&args.query).map_err(fail)?;
        let max_bytes = 256;
        let rows: Vec<(String, JsonMap<String, Value>)> = match &doc.kind {
            DocKind::Byml { root, .. } => {
                let hits = expr::byml_get(root, &path).map_err(fail)?;
                if hits.len() != 1 {
                    tool_bail!("doc_table needs a single container at {:?}", args.query);
                }
                match hits[0].node {
                    Byml::Array(items) => items
                        .iter()
                        .enumerate()
                        .map(|(index, item)| {
                            let value = render::byml_json(item, max_bytes);
                            (index.to_string(), as_row(value))
                        })
                        .collect(),
                    _ => tool_bail!("doc_table needs an array of maps for BYML documents"),
                }
            }
            DocKind::Aamp(root) => {
                let hits = expr::aamp_get(&root.param_root, &path).map_err(fail)?;
                if hits.len() != 1 {
                    tool_bail!("doc_table needs a single container at {:?}", args.query);
                }
                match hits[0].node {
                    PKind::List(list) => list
                        .objects
                        .iter()
                        .enumerate()
                        .map(|(index, (name, object))| {
                            let label =
                                expr::display_name(name.hash(), index, hits[0].hash);
                            let value = render::param_json(
                                PKind::Obj(object),
                                name.hash(),
                                max_bytes,
                            );
                            (label, as_row(value))
                        })
                        .collect(),
                    PKind::Obj(object) => object
                        .iter()
                        .enumerate()
                        .map(|(index, (name, param))| {
                            let label = expr::display_name(name.hash(), index, hits[0].hash);
                            let mut row = JsonMap::new();
                            row.insert(
                                "type".to_owned(),
                                json!(render::param_type_name(param)),
                            );
                            row.insert(
                                "value".to_owned(),
                                render::param_json(
                                    PKind::Param(param),
                                    name.hash(),
                                    max_bytes,
                                ),
                            );
                            (label, row)
                        })
                        .collect(),
                    PKind::Param(_) => tool_bail!("doc_table needs a parameter list or object"),
                }
            }
            _ => tool_bail!("doc_table works on BYML and AAMP documents"),
        };
        let columns = args.columns.unwrap_or_default();
        let (limit, offset) = paginate(args.limit, args.offset, self.store.cfg.max_items);
        Ok(Json(render::table_rows(rows, &columns, limit, offset)))
    }

    #[tool(
        description = "Resolve AAMP parameter name hashes to strings using the built-in \
                       BOTW name table. Pass decimal or 0x-prefixed CRC32 values."
    )]
    async fn aamp_names(&self, Parameters(args): Parameters<AampNamesArgs>) -> ToolResult {
        let table = get_default_name_table();
        let index = args.index.unwrap_or(0);
        let parent_hash = args.parent_hash.unwrap_or(0);
        let mut names = Vec::new();
        for raw in &args.hashes {
            let hash = expr::parse_hash(raw)
                .with_context(|| format!("{raw:?} is not a decimal or 0x CRC32 value"))
                .map_err(fail)?;
            let name = table
                .get_name(hash, index, parent_hash)
                .map(|name| name.to_string());
            names.push(json!({"hash": hash, "name": name}));
        }
        Ok(Json(json!({"names": names})))
    }

    #[tool(
        description = "Convert a document between binary and YAML. `to: yaml` reads a binary \
                       document and writes roead YAML (BYML/AAMP), MSYT YAML or RSTB JSON; \
                       `to: binary` reads that text (or re-encodes a binary document) and \
                       writes the binary, optionally Yaz0-compressed. The usual edit loop is \
                       convert to yaml, edit the file, convert back, then sarc_write it in."
    )]
    async fn convert(&self, Parameters(args): Parameters<ConvertArgs>) -> ToolResult {
        let output = expand_path(&args.output);
        self.store.check_writable(&output).map_err(fail)?;
        let to = args.to.to_ascii_lowercase();
        let requested = args
            .format
            .as_deref()
            .map(parse_format)
            .transpose()
            .map_err(fail)?;

        match to.as_str() {
            "yaml" | "yml" | "text" | "json" => {
                let opened = self.store.open(&args.path).map_err(fail)?;
                if matches!(opened.format, Format::Binary) {
                    tool_bail!(
                        "{} is not a recognizable document ({} bytes); nothing to convert",
                        args.path,
                        opened.bytes.len()
                    );
                }
                let doc = Doc::load(&opened).map_err(fail)?;
                let text = doc.to_text().map_err(fail)?;
                self.store.write(&output, text.as_bytes()).map_err(fail)?;
                Ok(Json(json!({
                    "path": args.path,
                    "output": output,
                    "format": doc.format().name(),
                    "bytes": text.len(),
                })))
            }
            "binary" | "bin" => {
                let opened = self.store.open(&args.path).map_err(fail)?;
                let raw = opened.bytes.as_slice();
                let source_is_document = matches!(
                    opened.format,
                    Format::Byml | Format::Aamp | Format::Msbt | Format::Rstb
                );
                let target = requested
                    .or_else(|| format_from_ext(ext_of(&args.output).unwrap_or("")))
                    .or_else(|| format_from_ext(ext_of(&args.path).unwrap_or("")))
                    .or_else(|| {
                        std::str::from_utf8(raw)
                            .ok()
                            .and_then(sniff_text)
                    })
                    .context("cannot tell which format to write; pass `format`")
                    .map_err(fail)?;
                if matches!(target, Format::Sarc | Format::Binary) {
                    tool_bail!("cannot encode a document as {}", target.name());
                }
                let endian = parse_endian(args.endian.as_deref()).map_err(fail)?;
                let encoding = parse_encoding(args.encoding.as_deref()).map_err(fail)?;
                // A document keeps the byte order and version it arrived with;
                // `endian` only applies to text that has none.
                let (bytes, compressed, written_endian) = if source_is_document {
                    let doc = Doc::load(&opened).map_err(fail)?;
                    let version = match doc.kind {
                        DocKind::Byml { .. } => args.version,
                        _ => None,
                    };
                    (
                        doc.to_binary(version).map_err(fail)?,
                        opened.outer_compressed,
                        doc.endian,
                    )
                } else {
                    let text = std::str::from_utf8(raw)
                        .context("the source is neither a document nor UTF-8 text")
                        .map_err(fail)?;
                    (
                        encode_text(text, target, endian, args.version, encoding)
                            .map_err(fail)?,
                        false,
                        endian,
                    )
                };
                let compress = match args.compression.as_deref().unwrap_or("auto") {
                    "auto" => compressed,
                    "yaz0" | "compress" => true,
                    "none" | "off" => false,
                    other => tool_bail!("unknown compression {other:?}: use auto, yaz0 or none"),
                };
                let bytes = if compress {
                    roead::yaz0::compress(&bytes)
                } else {
                    bytes
                };
                self.store.write(&output, &bytes).map_err(fail)?;
                Ok(Json(json!({
                    "path": args.path,
                    "output": output,
                    "format": target.name(),
                    "endian": endian_name(written_endian),
                    "yaz0": compress,
                    "bytes": bytes.len(),
                })))
            }
            other => tool_bail!("unknown conversion {other:?}: use yaml or binary"),
        }
    }

    #[tool(
        description = "Extract every member of a SARC archive to a directory, keeping the \
                       member names as paths. Optionally decompress Yaz0 members."
    )]
    async fn extract(&self, Parameters(args): Parameters<ExtractArgs>) -> ToolResult {
        if args.path.contains("//") {
            tool_bail!("extract takes a whole archive file, not an archive member");
        }
        let opened = self.store.open(&args.path).map_err(fail)?;
        let offset = sarc_offset(&opened.bytes).context("not a SARC archive").map_err(fail)?;
        let archive = Sarc::new(&opened.bytes[offset..])
            .context("the SARC table could not be parsed")
            .map_err(fail)?;
        let outdir = expand_path(&args.output_dir);
        let filter = args.inner.as_deref().map(|value| value.to_lowercase());
        let decompress = args.decompress.unwrap_or(false);
        let limit = args.limit.unwrap_or(usize::MAX);

        let mut written = Vec::new();
        for file in archive.files() {
            if written.len() >= limit {
                break;
            }
            let Some(name) = file.name() else {
                continue;
            };
            let name = name.trim_start_matches('/').to_owned();
            if let Some(filter) = &filter
                && !name.to_lowercase().contains(filter)
            {
                continue;
            }
            let (name, bytes) = if decompress && is_yaz0(file.data()) {
                (
                    strip_yaz0_prefix(&name),
                    roead::yaz0::decompress(file.data())
                        .with_context(|| format!("bad Yaz0 data in {name}"))
                        .map_err(fail)?,
                )
            } else {
                (name, file.data().to_vec())
            };
            let target = outdir.join(&name);
            self.store.check_writable(&target).map_err(fail)?;
            self.store.write(&target, &bytes).map_err(fail)?;
            written.push(json!({"name": name, "file": target, "bytes": bytes.len()}));
        }
        Ok(Json(json!({
            "path": args.path,
            "output_dir": outdir,
            "count": written.len(),
            "files": written,
        })))
    }

    #[tool(
        description = "Replace (or add) one member of a SARC archive. The archive is rebuilt \
                       and every other member is verified byte-identical before anything is \
                       written. Existing members keep their compression."
    )]
    async fn sarc_write(&self, Parameters(args): Parameters<SarcWriteArgs>) -> ToolResult {
        if args.path.contains("//") {
            tool_bail!("sarc_write takes the archive file itself; nested archives need extracting first");
        }
        let opened = self.store.open(&args.path).map_err(fail)?;
        let data = self.store.read_file(&opened.fs_path).map_err(fail)?;
        let data = if is_yaz0(&data) {
            roead::yaz0::decompress(data.as_slice())
                .context("bad Yaz0 data in the archive")
                .map_err(fail)?
        } else {
            data.to_vec()
        };
        let payload_path = expand_path(&args.data_path);
        let payload = std::fs::read(&payload_path)
            .with_context(|| format!("cannot read {}", payload_path.display()))
            .map_err(fail)?;
        let compress = match args.compress.as_deref().unwrap_or("auto") {
            "auto" => None,
            "yaz0" | "compress" | "true" => Some(true),
            "none" | "off" | "false" => Some(false),
            other => tool_bail!("unknown compression {other:?}: use auto, yaz0 or none"),
        };
        let rebuild = sarc::write_member(&data, &args.member, &payload, compress).map_err(fail)?;
        let bytes = if opened.outer_compressed {
            roead::yaz0::compress(&rebuild.bytes)
        } else {
            rebuild.bytes.clone()
        };
        let target = self
            .store
            .output_path(Some(&opened.fs_path), args.output.as_deref())
            .map_err(fail)?;
        self.store.write(&target, &bytes).map_err(fail)?;
        Ok(Json(json!({
            "path": args.path,
            "output": target,
            "member": rebuild.member_name,
            "member_compressed": rebuild.member_compressed,
            "verified_members": rebuild.verified,
            "archive_endian": endian_name(rebuild.endian),
            "prefix_bytes": rebuild.prefix_len,
            "bytes": bytes.len(),
        })))
    }

    #[tool(
        description = "Set one value in a BYML or AAMP document. The value is roead YAML, so \
                       typed fields keep their exact type (`!u 5`, `!vec3 [1, 2, 3]`, \
                       `!str64 Foo`); plain scalars are coerced to the existing AAMP field \
                       type. Writes through the safety rules: pass `output` the first time."
    )]
    async fn doc_set(&self, Parameters(args): Parameters<SetArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let mut doc = Doc::load(&opened).map_err(fail)?;
        let path = Path::parse(&args.target).map_err(fail)?;
        match &mut doc.kind {
            DocKind::Byml { root, .. } => {
                let value = parse_by_value(&args.value).map_err(fail)?;
                expr::byml_set(root, &path, value).map_err(fail)?;
            }
            DocKind::Aamp(root) => {
                let value = prepare_aamp_value(&root.param_root, &path, &args.value)
                    .map_err(fail)?;
                expr::aamp_set(&mut root.param_root, &path, value).map_err(fail)?;
            }
            DocKind::Msyt { .. } => tool_bail!("use msyt_set for message archives"),
            DocKind::Rstb(_) => tool_bail!("use rstb_set for resource size tables"),
        }
        let payload = doc.to_binary(None).map_err(fail)?;
        let saved = save_payload(&self.store, &opened, &payload, args.output.as_deref())
            .map_err(fail)?;
        Ok(Json(json!({
            "path": args.path,
            "target": args.target,
            "format": doc.format().name(),
            "output": saved.output,
            "bytes": saved.bytes,
            "yaz0": saved.compressed,
            "rebuilt_archives": saved.rebuilt_archives,
            "verified_members": saved.verified_members,
        })))
    }

    #[tool(
        description = "Remove one key (or array element) from a BYML or AAMP document."
    )]
    async fn doc_remove(&self, Parameters(args): Parameters<RemoveArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let mut doc = Doc::load(&opened).map_err(fail)?;
        let path = Path::parse(&args.target).map_err(fail)?;
        match &mut doc.kind {
            DocKind::Byml { root, .. } => expr::byml_remove(root, &path).map_err(fail)?,
            DocKind::Aamp(root) => {
                expr::aamp_remove(&mut root.param_root, &path).map_err(fail)?
            }
            DocKind::Msyt { .. } => tool_bail!("message archives have no removable keys"),
            DocKind::Rstb(_) => tool_bail!("use rstb_set with a missing estimate to drop a table entry"),
        }
        let payload = doc.to_binary(None).map_err(fail)?;
        let saved = save_payload(&self.store, &opened, &payload, args.output.as_deref())
            .map_err(fail)?;
        Ok(Json(json!({
            "path": args.path,
            "target": args.target,
            "output": saved.output,
            "bytes": saved.bytes,
            "rebuilt_archives": saved.rebuilt_archives,
            "verified_members": saved.verified_members,
        })))
    }

    #[tool(
        description = "List the messages in an MSBT archive with a text preview of each."
    )]
    async fn msyt_list(&self, Parameters(args): Parameters<MsytListArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let doc = Doc::load(&opened).map_err(fail)?;
        let DocKind::Msyt { doc, .. } = &doc.kind else {
            tool_bail!("msyt_list needs an MSBT message archive");
        };
        let filter = args.pattern.as_deref().map(|value| value.to_lowercase());
        let rows: Vec<(String, String)> = doc
            .entries
            .iter()
            .filter(|(label, entry)| match &filter {
                Some(filter) => {
                    label.to_lowercase().contains(filter)
                        || entry_preview(entry).to_lowercase().contains(filter)
                }
                None => true,
            })
            .map(|(label, entry)| (label.clone(), entry_preview(entry)))
            .collect();
        let total = rows.len();
        let (limit, offset) = paginate(args.limit, args.offset, self.store.cfg.max_items);
        let shown: Vec<Value> = rows
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(label, preview)| json!({"label": label, "text": preview}))
            .collect();
        Ok(Json(json!({
            "path": args.path,
            "total": total,
            "offset": offset,
            "truncated": offset + shown.len() < total,
            "messages": shown,
        })))
    }

    #[tool(
        description = "Read one MSBT message in full: attributes and contents as JSON. The \
                       `contents` array can be edited and passed back to msyt_set."
    )]
    async fn msyt_get(&self, Parameters(args): Parameters<MsytGetArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let doc = Doc::load(&opened).map_err(fail)?;
        let DocKind::Msyt { doc, .. } = &doc.kind else {
            tool_bail!("msyt_get needs an MSBT message archive");
        };
        let entry = doc
            .entries
            .get(&args.label)
            .with_context(|| format!("no message labelled {:?}", args.label))
            .map_err(fail)?;
        Ok(Json(json!({
            "path": args.path,
            "label": args.label,
            "attributes": entry.attributes,
            "contents": entry.contents,
        })))
    }

    #[tool(
        description = "Set one MSBT message. Pass `text` for a plain string, or `contents` \
                       (as returned by msyt_get) to keep control tags. `attributes` sets the \
                       attribute string; `create` adds a missing label."
    )]
    async fn msyt_set(&self, Parameters(args): Parameters<MsytSetArgs>) -> ToolResult {
        if args.text.is_some() == args.contents.is_some() {
            tool_bail!("pass exactly one of `text` or `contents`");
        }
        let opened = self.store.open(&args.path).map_err(fail)?;
        let mut doc = Doc::load(&opened).map_err(fail)?;
        let DocKind::Msyt { doc: msyt_doc, .. } = &mut doc.kind else {
            tool_bail!("msyt_set needs an MSBT message archive");
        };
        let contents = match (args.text, args.contents) {
            (Some(text), _) => vec![Content::Text(text)],
            (None, Some(value)) => serde_json::from_value::<Vec<Content>>(value)
                .context("`contents` must be an array of msyt content objects")
                .map_err(fail)?,
            (None, None) => unreachable!("checked above"),
        };
        let existing = msyt_doc.entries.get_mut(&args.label);
        match (existing, args.create.unwrap_or(false)) {
            (Some(entry), _) => {
                entry.contents = contents;
                if let Some(attributes) = args.attributes {
                    entry.attributes = if attributes.is_empty() {
                        None
                    } else {
                        Some(attributes)
                    };
                }
            }
            (None, true) => {
                msyt_doc.entries.insert(
                    args.label.clone(),
                    msyt::model::Entry {
                        attributes: args
                            .attributes
                            .filter(|attributes| !attributes.is_empty()),
                        contents,
                    },
                );
            }
            (None, false) => tool_bail!(
                "no message labelled {:?}; pass create = true to add it",
                args.label
            ),
        }
        let payload = doc.to_binary(None).map_err(fail)?;
        let saved = save_payload(&self.store, &opened, &payload, args.output.as_deref())
            .map_err(fail)?;
        Ok(Json(json!({
            "path": args.path,
            "label": args.label,
            "output": saved.output,
            "bytes": saved.bytes,
            "rebuilt_archives": saved.rebuilt_archives,
            "verified_members": saved.verified_members,
        })))
    }

    #[tool(
        description = "Look up a resource size table entry by name (no `s` prefix) or CRC32 \
                       hash. Returns the value, or null when absent."
    )]
    async fn rstb_get(&self, Parameters(args): Parameters<RstbGetArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let doc = Doc::load(&opened).map_err(fail)?;
        let DocKind::Rstb(table) = &doc.kind else {
            tool_bail!("rstb_get needs a resource size table");
        };
        let value = match (args.name.as_deref(), args.hash) {
            (Some(name), _) => table.get(name),
            (None, Some(hash)) => table.get(hash),
            (None, None) => tool_bail!("pass `name` or `hash`"),
        };
        Ok(Json(json!({
            "path": args.path,
            "name": args.name,
            "hash": args.hash,
            "value": value,
            "entries": table.len(),
        })))
    }

    #[tool(
        description = "Record the size estimate for a changed file in the resource size table \
                       (the table may only grow; a smaller estimate keeps the old value). The \
                       table is written Yaz0-compressed, as the game expects."
    )]
    async fn rstb_set(&self, Parameters(args): Parameters<RstbSetArgs>) -> ToolResult {
        let opened = self.store.open(&args.path).map_err(fail)?;
        let mut doc = Doc::load(&opened).map_err(fail)?;
        let DocKind::Rstb(table) = &mut doc.kind else {
            tool_bail!("rstb_set needs a resource size table");
        };
        let data_path = expand_path(&args.data_path);
        let data = std::fs::read(&data_path)
            .with_context(|| format!("cannot read {}", data_path.display()))
            .map_err(fail)?;
        let endian = parse_endian(args.endian.as_deref()).map_err(fail)?;
        let estimate = calc::estimate_from_slice_and_name(&data, &args.name, rstb_endian(endian));
        let previous = table.get(args.name.as_str());
        let (value, note) = match (estimate, previous) {
            (Some(new), Some(old)) if new > old => (Some(new), "raised"),
            (Some(new), Some(old)) if new < old => (Some(old), "kept: the table may only grow"),
            (Some(new), _) => (Some(new), "set"),
            (None, _) => (None, "entry removed: no size could be estimated"),
        };
        match value {
            Some(value) => {
                table
                    .set(args.name.as_str(), value)
                    .map_err(fail)?;
            }
            None => {
                table.remove(args.name.as_str());
            }
        }
        let payload = doc.to_binary(None).map_err(fail)?;
        let saved = save_payload(&self.store, &opened, &payload, args.output.as_deref())
            .map_err(fail)?;
        Ok(Json(json!({
            "path": args.path,
            "name": args.name,
            "output": saved.output,
            "previous": previous,
            "value": value,
            "note": note,
            "bytes": saved.bytes,
        })))
    }
}

#[tool_handler]
impl ServerHandler for Botw {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Breath of the Wild data inspection and editing. Start with `info`, then \
                 `find`/`sarc_list` to locate resources, `doc_outline`/`doc_get`/`doc_table` \
                 to read them, and `convert` to move a document to YAML and back. Edits are \
                 written only to paths you pass as `output`; the game dump is never touched."
                    .to_owned(),
            )
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn rstb_endian(endian: Endian) -> rstb::Endian {
    match endian {
        Endian::Big => rstb::Endian::Big,
        Endian::Little => rstb::Endian::Little,
    }
}

fn byml_root_kind(root: &Byml) -> &'static str {
    match root {
        Byml::Array(_) => "array",
        Byml::Map(_) => "map",
        Byml::HashMap(_) | Byml::ValueHashMap(_) => "hash",
        Byml::Null => "null",
        _ => "scalar",
    }
}

fn byml_root_len(root: &Byml) -> usize {
    match root {
        Byml::Array(items) => items.len(),
        Byml::Map(map) => map.len(),
        Byml::HashMap(map) => map.len(),
        Byml::ValueHashMap(map) => map.len(),
        _ => 0,
    }
}

fn hex_prefix(bytes: &[u8], limit: usize) -> String {
    let used = limit.min(bytes.len());
    let mut out = String::with_capacity(used * 2);
    for byte in &bytes[..used] {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn prepare_aamp_value(
    root: &ParameterList,
    path: &Path,
    snippet: &str,
) -> Result<roead::aamp::Parameter> {
    match expr::aamp_slot(root, path)? {
        expr::Slot::Param(existing) => Ok(coerce_param(existing, parse_param_value(snippet)?)),
        expr::Slot::Missing => match expr::aamp_parent_kind(root, path)? {
            expr::ParentKind::Obj => parse_param_value(snippet),
            expr::ParentKind::List => bail!(
                "this path names an object or list inside a parameter list; doc_set edits \
                 parameters, so convert the document to YAML to add structures"
            ),
        },
        expr::Slot::Object(object) => bail!(
            "this path names an object ({} parameters); doc_set edits parameters (use \
             convert/YAML to replace whole structures)",
            object.len()
        ),
        expr::Slot::List(list) => bail!(
            "this path names a list ({} objects, {} lists); doc_set edits parameters (use \
             convert/YAML to replace whole structures)",
            list.objects.len(),
            list.lists.len()
        ),
    }
}

fn as_row(value: Value) -> JsonMap<String, Value> {
    match value {
        Value::Object(map) => map,
        other => {
            let mut row = JsonMap::new();
            row.insert("value".to_owned(), other);
            row
        }
    }
}

fn search_value(
    value: &Value,
    path: &str,
    needle: &str,
    keys: bool,
    values: bool,
    limit: usize,
    out: &mut Vec<Value>,
) {
    if out.len() >= limit {
        return;
    }
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            for (key, child) in entries {
                if out.len() >= limit {
                    return;
                }
                let child_path = if path.is_empty() {
                    format!("/{key}")
                } else {
                    format!("{path}/{key}")
                };
                if keys && key.to_lowercase().contains(needle) {
                    out.push(json!({"path": child_path, "match": "key"}));
                }
                search_value(child, &child_path, needle, keys, values, limit, out);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                if out.len() >= limit {
                    return;
                }
                let child_path = format!("{path}/[{index}]");
                search_value(child, &child_path, needle, keys, values, limit, out);
            }
        }
        Value::String(text) => {
            if values && text.to_lowercase().contains(needle) {
                out.push(json!({"path": path, "match": "value", "value": text}));
            }
        }
        Value::Null => {}
        other => {
            if values && other.to_string().to_lowercase().contains(needle) {
                out.push(json!({"path": path, "match": "value", "value": other}));
            }
        }
    }
}

fn entry_preview(entry: &msyt::model::Entry) -> String {
    let mut text = String::new();
    for content in &entry.contents {
        match content {
            Content::Text(run) => text.push_str(run),
            Content::Control(_) => text.push_str("{tag}"),
        }
    }
    let mut chars = text.chars();
    let preview: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

fn strip_yaz0_prefix(name: &str) -> String {
    let Some(dot) = name.rfind('.') else {
        return name.to_owned();
    };
    let (stem, ext) = name.split_at(dot + 1);
    if ext.len() > 1 && !matches!(ext, "sarc" | "stats" | "stera") && ext.starts_with('s') {
        format!("{stem}{}", &ext[1..])
    } else {
        name.to_owned()
    }
}

/// Keep as many whole matches as fit in `budget` characters. A match too big to
/// fit on its own is replaced by a stub that says so, rather than flooding the
/// response with a value the caller cannot use. Returns the kept matches and any
/// notes worth appending.
fn fit_matches(matches: Vec<Value>, budget: usize) -> (Vec<Value>, Vec<String>, bool) {
    let mut kept = Vec::new();
    let mut used = 0usize;
    let mut dropped = 0usize;
    let mut stubbed = false;
    for entry in matches {
        let size = serde_json::to_string(&entry).map_or(0, |text| text.len());
        if used + size <= budget {
            used += size;
            kept.push(entry);
            continue;
        }
        if kept.is_empty() {
            let path = entry.get("path").cloned().unwrap_or(Value::Null);
            kept.push(json!({
                "path": path,
                "value": {
                    "$omitted": format!("{size} characters, over the response budget"),
                    "hint": "ask for a narrower path, or use doc_outline or doc_table",
                },
            }));
            stubbed = true;
        } else {
            dropped += 1;
        }
    }
    let mut notes = Vec::new();
    if dropped > 0 {
        notes.push(format!(
            "{dropped} more matches were dropped to keep this response small; \
             narrow the query (e.g. add a key or an index)"
        ));
    }
    (kept, notes, dropped > 0 || stubbed)
}
