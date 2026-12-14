use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use anyhow::{Context, Result, bail};
use roead::{Endian, sarc::Sarc};

use crate::{
    config::{Config, Layer},
    sniff::{Format, is_yaz0, sarc_offset, sniff},
};

pub struct Store {
    pub cfg: Config,
    cache: Mutex<HashMap<PathBuf, Cached>>,
    written: Mutex<HashMap<PathBuf, ()>>,
}

struct Cached {
    len: u64,
    mtime: Option<SystemTime>,
    bytes: Arc<Vec<u8>>,
}

pub struct Resolved {
    pub path: PathBuf,
    pub layer: Option<Layer>,
    /// Canonical resource path (no Yaz0 `s` prefix), when it can be worked out.
    pub canonical: Option<String>,
}

pub struct Opened {
    pub address: String,
    pub fs_path: PathBuf,
    pub layer: Option<Layer>,
    /// Fully decompressed final payload.
    pub bytes: Arc<Vec<u8>>,
    /// Compression layers peeled off, outermost first (`yaz0`, `sarc`, ...).
    pub layers: Vec<&'static str>,
    pub format: Format,
    pub endian: Option<Endian>,
    pub byml_version: Option<u16>,
    /// Canonical resource path, when it can be worked out.
    pub canonical: Option<String>,
    /// Size of the file as it sits on disk.
    pub original_len: usize,
    /// Whether the file itself (before any SARC descent) was Yaz0-compressed.
    pub outer_compressed: bool,
    pub parse_error: Option<String>,
}

impl Store {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            cache: Mutex::new(HashMap::new()),
            written: Mutex::new(HashMap::new()),
        }
    }

    // ------------------------------------------------------------------
    // Paths
    // ------------------------------------------------------------------

    /// Resolve a resource path: either an existing filesystem path, or a
    /// canonical resource path looked up in the configured dump roots.
    pub fn resolve(&self, address: &str) -> Result<Resolved> {
        let outer = address.split("//").next().unwrap_or(address);
        let path = Path::new(outer);
        if path.is_file() {
            return Ok(Resolved {
                canonical: self.canonical_of(path),
                path: path.to_path_buf(),
                layer: None,
            });
        }
        if self.cfg.has_roots() {
            let canonical = normalize_canonical(outer);
            for (root, layer) in &self.cfg.roots {
                if let Some(found) = try_root(root, &canonical) {
                    return Ok(Resolved {
                        path: found,
                        layer: Some(*layer),
                        canonical: Some(canonical),
                    });
                }
            }
        }
        bail!(
            "no such file: {address}\n\
             hint: pass an absolute path, or configure --base/--update/--dlc so canonical \
             resource paths resolve"
        )
    }

    /// Find a canonical resource path in the configured roots.
    pub fn locate(&self, canonical: &str) -> Option<Resolved> {
        let canonical = normalize_canonical(canonical);
        self.cfg
            .roots
            .iter()
            .find_map(|(root, layer)| {
                try_root(root, &canonical).map(|path| Resolved {
                    path,
                    layer: Some(*layer),
                    canonical: Some(canonical.clone()),
                })
            })
    }

    /// Work out the canonical resource path for a file on disk, either by
    /// matching it against a configured root or by its own shape.
    pub fn canonical_of(&self, path: &Path) -> Option<String> {
        let absolute = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        for (root, _) in &self.cfg.roots {
            let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
            for base in root_bases(&root) {
                if let Ok(rest) = absolute.strip_prefix(&base)
                    && let Some(rest) = rest.to_str()
                {
                    return Some(strip_yaz0_prefix(&rest.replace('\\', "/")));
                }
            }
        }
        botw_utils::get_canon_name_without_root(path).map(|name| name.as_str().to_owned())
    }

    /// Read a file through the cache, keyed by path and invalidated on
    /// length/mtime changes.
    pub fn read_file(&self, path: &Path) -> Result<Arc<Vec<u8>>> {
        let meta = std::fs::metadata(path)
            .with_context(|| format!("cannot stat {}", path.display()))?;
        let len = meta.len();
        let mtime = meta.modified().ok();
        {
            let cache = self.cache.lock().unwrap();
            if let Some(hit) = cache.get(path)
                && hit.len == len
                && hit.mtime == mtime
            {
                return Ok(hit.bytes.clone());
            }
        }
        let bytes = std::fs::read(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let bytes = Arc::new(bytes);
        let mut cache = self.cache.lock().unwrap();
        cache.insert(
            path.to_path_buf(),
            Cached {
                len,
                mtime,
                bytes: bytes.clone(),
            },
        );
        Ok(bytes)
    }

    // ------------------------------------------------------------------
    // Opening resources (with automatic Yaz0 + SARC descent)
    // ------------------------------------------------------------------

    pub fn open(&self, address: &str) -> Result<Opened> {
        let resolved = self.resolve(address)?;
        let mut bytes = self.read_file(&resolved.path)?;
        let original_len = bytes.len();
        let outer_compressed = is_yaz0(&bytes);
        let mut layers = Vec::new();

        if is_yaz0(&bytes) {
            let decompressed = roead::yaz0::decompress(bytes.as_slice())
                .with_context(|| format!("bad Yaz0 data in {}", resolved.path.display()))?;
            bytes = Arc::new(decompressed);
            layers.push("yaz0");
        }

        let mut parts = address.split("//");
        let _outer = parts.next();
        for member in parts {
            let data = sarc_member(bytes.as_slice(), member)
                .with_context(|| format!("while reading {address}"))?;
            bytes = Arc::new(data);
            layers.push("sarc");
            if is_yaz0(&bytes) {
                let decompressed = roead::yaz0::decompress(bytes.as_slice())
                    .with_context(|| format!("bad Yaz0 data in member {member} of {address}"))?;
                bytes = Arc::new(decompressed);
                layers.push("yaz0");
            }
        }

        let info = sniff(&bytes);
        let mut parse_error = None;
        let format = match info.format {
            Format::Sarc => match Sarc::new(bytes.as_slice()) {
                Ok(_) => Format::Sarc,
                Err(e) => {
                    parse_error = Some(e.to_string());
                    Format::Binary
                }
            },
            f => f,
        };

        Ok(Opened {
            address: address.to_owned(),
            fs_path: resolved.path,
            layer: resolved.layer,
            bytes,
            layers,
            format,
            endian: info.endian,
            byml_version: info.version,
            canonical: resolved.canonical,
            original_len,
            outer_compressed,
            parse_error,
        })
    }

    // ------------------------------------------------------------------
    // Writing
    // ------------------------------------------------------------------

    /// Work out where a write should go, enforcing the safety rules:
    /// nothing inside a configured dump root, and a file the server has not
    /// written before needs an explicit output path.
    pub fn output_path(&self, existing: Option<&Path>, output: Option<&str>) -> Result<PathBuf> {
        let target = match output {
            Some(out) => expand_path(out),
            None => {
                let existing = existing.ok_or_else(|| {
                    anyhow::anyhow!("no output path: pass `output` to create a new file")
                })?;
                if !self.is_written(existing) {
                    bail!(
                        "refusing to overwrite {}: not written by this session.\n\
                         hint: pass `output` pointing at a scratch or mods directory",
                        existing.display()
                    );
                }
                existing.to_path_buf()
            }
        };
        self.check_writable(&target)?;
        Ok(target)
    }

    pub fn check_writable(&self, target: &Path) -> Result<()> {
        if self.cfg.read_only {
            bail!("server is running read-only; writing is disabled");
        }
        let probe = if target.exists() {
            std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf())
        } else {
            let parent = target.parent().unwrap_or(Path::new("."));
            std::fs::canonicalize(parent)
                .unwrap_or_else(|_| parent.to_path_buf())
                .join(target.file_name().unwrap_or_default())
        };
        for (root, _) in &self.cfg.roots {
            let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
            if probe.starts_with(&root) {
                bail!(
                    "refusing to write inside the game dump root {} (write to a mods directory instead)",
                    root.display()
                );
            }
        }
        Ok(())
    }

    pub fn write(&self, target: &Path, bytes: &[u8]) -> Result<()> {
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        std::fs::write(target, bytes)
            .with_context(|| format!("cannot write {}", target.display()))?;
        // The cache is keyed by length and mtime, which is not always enough.
        self.cache.lock().unwrap().remove(target);
        self.written
            .lock()
            .unwrap()
            .insert(target.to_path_buf(), ());
        Ok(())
    }

    pub fn is_written(&self, path: &Path) -> bool {
        self.written.lock().unwrap().contains_key(path)
    }
}

// ----------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------

pub fn expand_path(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

/// Canonical resource paths never carry a Yaz0 `s` prefix and use forward
/// slashes. Accept the game spelling too.
pub fn normalize_canonical(raw: &str) -> String {
    let raw = raw.replace('\\', "/");
    // Drop a leading content/romfs root if the caller passed one.
    let raw = raw
        .strip_prefix("content/")
        .or_else(|| raw.strip_prefix("romfs/"))
        .unwrap_or(&raw);
    strip_yaz0_prefix(raw)
}

pub fn strip_yaz0_prefix(path: &str) -> String {
    let Some(dot) = path.rfind('.') else {
        return path.to_owned();
    };
    if path.rfind('/').is_some_and(|slash| dot < slash) {
        return path.to_owned();
    }
    let (stem, ext) = path.split_at(dot + 1);
    if ext.len() > 1 && !matches!(ext, "sarc" | "stats" | "stera") && ext.starts_with('s') {
        return format!("{stem}{}", &ext[1..]);
    }
    path.to_owned()
}

fn with_yaz0_prefix(canonical: &str) -> Option<String> {
    let dot = canonical.rfind('.')?;
    if canonical.rfind('/').is_some_and(|slash| dot < slash) {
        return None;
    }
    let ext = &canonical[dot + 1..];
    if ext.is_empty() || ext.starts_with('s') {
        return None;
    }
    Some(format!("{}.s{ext}", &canonical[..dot]))
}

fn root_bases(root: &Path) -> Vec<PathBuf> {
    let mut bases = vec![
        root.to_path_buf(),
        root.join("content"),
        root.join("romfs"),
        root.join("content/0010"),
        root.join("aoc/0010"),
        root.join("Aoc/0010"),
        root.join("01007EF00011E000/romfs"),
        root.join("01007EF00011F001/romfs"),
        root.join("atmosphere/contents/01007EF00011E000/romfs"),
        root.join("atmosphere/contents/01007EF00011F001/romfs"),
    ];
    bases.sort();
    bases.dedup();
    bases
}

/// The spellings a canonical path can take on disk: as given, and with the
/// Yaz0 `s` pushed into the extension.
fn relatives(canonical: &str) -> Vec<String> {
    let mut out = vec![canonical.to_owned()];
    if let Some(prefixed) = with_yaz0_prefix(canonical) {
        out.push(prefixed);
    }
    out
}

fn try_root(root: &Path, canonical: &str) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    let mut variants = Vec::new();
    // DLC names keep an `Aoc/0010/` prefix; some dumps drop it.
    if let Some(rest) = canonical.strip_prefix("Aoc/0010/") {
        variants.push(rest.to_owned());
    }
    variants.push(canonical.to_owned());

    for variant in &variants {
        for base in root_bases(root) {
            for rel in relatives(variant) {
                candidates.push(base.join(rel));
            }
        }
    }

    // A DLC root often starts at the pack id: `…/content/0010/Map/…`.
    if let Some(rest) = canonical.strip_prefix("Aoc/")
        && let Some((pack, inner)) = rest.split_once('/')
    {
        for base in [root.to_path_buf(), root.join("content")] {
            for rel in relatives(inner) {
                candidates.push(base.join(pack).join(rel));
            }
        }
    }

    candidates.into_iter().find(|candidate| candidate.is_file())
}

/// Whether two member names refer to the same entry. Archive names carry the
/// Yaz0 `s` prefix, while a canonical name does not, and archives are
/// inconsistent about the leading slash and letter case.
pub fn same_member(stored: &str, wanted: &str) -> bool {
    let stored = stored.trim_start_matches('/');
    let wanted = wanted.trim_start_matches('/');
    stored.eq_ignore_ascii_case(wanted)
        || strip_yaz0_prefix(stored).eq_ignore_ascii_case(wanted)
        || strip_yaz0_prefix(wanted).eq_ignore_ascii_case(stored)
}

/// Extract a member from a SARC archive held in `data`.
pub fn sarc_member(data: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut offsets = vec![0usize];
    if let Some(offset) = sarc_offset(data)
        && offset != 0
    {
        offsets.push(offset);
    }
    for offset in offsets {
        let slice = &data[offset..];
        let Ok(sarc) = Sarc::new(slice) else {
            continue;
        };
        let candidates = [name.to_owned(), format!("/{name}")];
        for candidate in &candidates {
            if let Some(file) = sarc.get(candidate) {
                return Ok(file.data().to_vec());
            }
        }
        for file in sarc.files() {
            if let Some(file_name) = file.name()
                && same_member(file_name, name)
            {
                return Ok(file.data().to_vec());
            }
        }
        let mut available: Vec<String> = sarc
            .files()
            .filter_map(|f| f.name().map(|name| name.to_owned()))
            .take(12)
            .collect();
        available.sort_unstable();
        let prefix = if available.is_empty() {
            String::new()
        } else {
            format!("\nfirst members: {}", available.join(", "))
        };
        bail!("SARC has no member {name:?}{prefix}");
    }
    bail!("not a SARC archive: {name:?} cannot be read from it")
}
