//! Documents: loading, text/binary encoding, and writing back to disk.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use msyt::Msyt;
use roead::{Endian, aamp::ParameterIO, byml::Byml};
use rstb::ResourceSizeTable;

use crate::{
    resolve::{Opened, Store, sarc_member},
    sniff::{Format, is_yaz0},
};

pub enum DocKind {
    Byml { root: Byml, version: u16 },
    Aamp(ParameterIO),
    Msyt { doc: Msyt, encoding: msbt::Encoding },
    Rstb(ResourceSizeTable),
}

pub struct Doc {
    pub endian: Endian,
    pub kind: DocKind,
}

impl Doc {
    pub fn load(opened: &Opened) -> Result<Doc> {
        if let Some(error) = &opened.parse_error {
            bail!("{error}");
        }
        let endian = match opened.format {
            // An RSTB stores no byte-order marker; its layout decides.
            Format::Rstb => rstb_source_endian(&opened.bytes).unwrap_or(Endian::Little),
            _ => opened.endian.unwrap_or(Endian::Big),
        };
        let kind = match opened.format {
            Format::Byml => DocKind::Byml {
                root: Byml::from_binary(opened.bytes.as_slice())
                    .context("could not parse the BYML document")?,
                version: opened.byml_version.unwrap_or(2),
            },
            Format::Aamp => DocKind::Aamp(
                ParameterIO::from_binary(opened.bytes.as_slice())
                    .context("could not parse the AAMP document")?,
            ),
            Format::Msbt => DocKind::Msyt {
                doc: Msyt::from_msbt_bytes(opened.bytes.as_slice())
                    .context("could not parse the MSBT document")?,
                encoding: detect_msbt_encoding(&opened.bytes)?,
            },
            Format::Rstb => DocKind::Rstb(
                ResourceSizeTable::from_binary(opened.bytes.as_slice())
                    .map_err(|error| anyhow::anyhow!("{error}"))
                    .context("could not parse the resource size table")?,
            ),
            Format::Sarc => bail!(
                "this is a SARC archive, not a document; use sarc_list, extract or sarc_write"
            ),
            Format::Binary => bail!("unrecognized file format; nothing to read as a document"),
        };
        Ok(Doc { endian, kind })
    }

    pub fn format(&self) -> Format {
        match self.kind {
            DocKind::Byml { .. } => Format::Byml,
            DocKind::Aamp(_) => Format::Aamp,
            DocKind::Msyt { .. } => Format::Msbt,
            DocKind::Rstb(_) => Format::Rstb,
        }
    }

    pub fn to_text(&self) -> Result<String> {
        match &self.kind {
            DocKind::Byml { root, .. } => root.try_to_text().map_err(Into::into),
            DocKind::Aamp(root) => root.try_to_text().map_err(Into::into),
            DocKind::Msyt { doc, .. } => msyt::yaml::to_string(doc),
            DocKind::Rstb(table) => table.to_text().map_err(Into::into),
        }
    }

    pub fn to_binary(&self, version: Option<u16>) -> Result<Vec<u8>> {
        match &self.kind {
            DocKind::Byml { root, version: source } => {
                let version = version.unwrap_or(*source);
                if !(2..=4).contains(&version) {
                    bail!(
                        "BYML version {version} cannot be written by roead (2-4 only); \
                         pass version = 2 to rewrite it as a current document"
                    );
                }
                Ok(root.to_binary_with_version(self.endian, version))
            }
            DocKind::Aamp(root) => Ok(root.to_binary()),
            DocKind::Msyt { doc, encoding } => doc
                .clone()
                .into_msbt_bytes_with_encoding(*encoding, msyt_endian(self.endian)),
            DocKind::Rstb(table) => table
                .to_compressed_binary(rstb_endian(self.endian))
                .map_err(|error| anyhow::anyhow!("{error}")),
        }
    }
}

/// The byte order a resource size table was written in, read from its layout.
fn rstb_source_endian(bytes: &[u8]) -> Option<Endian> {
    let view = rstb::view::ResourceSizeTableRef::from_binary(bytes).ok()?;
    Some(match view.endian() {
        rstb::Endian::Big => Endian::Big,
        rstb::Endian::Little => Endian::Little,
    })
}

fn detect_msbt_encoding(bytes: &[u8]) -> Result<msbt::Encoding> {
    match bytes.get(12) {
        Some(0) => Ok(msbt::Encoding::Utf8),
        Some(1) => Ok(msbt::Encoding::Utf16),
        Some(2) => Ok(msbt::Encoding::Utf32),
        Some(other) => bail!("unknown MSBT text encoding {other}"),
        None => bail!("truncated MSBT header"),
    }
}

fn msyt_endian(endian: Endian) -> msyt::Endianness {
    match endian {
        Endian::Big => msyt::Endianness::Big,
        Endian::Little => msyt::Endianness::Little,
    }
}

fn rstb_endian(endian: Endian) -> rstb::Endian {
    match endian {
        Endian::Big => rstb::Endian::Big,
        Endian::Little => rstb::Endian::Little,
    }
}

/// Encode text into a binary document of the target format.
pub fn encode_text(
    text: &str,
    target: Format,
    endian: Endian,
    version: Option<u16>,
    encoding: msbt::Encoding,
) -> Result<Vec<u8>> {
    match target {
        Format::Byml => {
            let root = Byml::from_text(text).context("could not parse the BYML YAML")?;
            let version = version.unwrap_or(2);
            if !(2..=4).contains(&version) {
                bail!("BYML version {version} cannot be written (2-4 only)");
            }
            Ok(root.to_binary_with_version(endian, version))
        }
        Format::Aamp => {
            let root = ParameterIO::from_text(text).context("could not parse the AAMP YAML")?;
            Ok(root.to_binary())
        }
        Format::Msbt => {
            let doc = msyt::yaml::from_str(text).context("could not parse the MSYT YAML")?;
            doc.into_msbt_bytes_with_encoding(encoding, msyt_endian(endian))
                .context("could not write the MSBT")
        }
        Format::Rstb => {
            let table = ResourceSizeTable::from_text(text)
                .map_err(|error| anyhow::anyhow!("{error}"))
                .context("could not parse the resource size table JSON")?;
            table
                .to_compressed_binary(rstb_endian(endian))
                .map_err(|error| anyhow::anyhow!("{error}"))
        }
        Format::Sarc | Format::Binary => bail!("cannot encode text as {}", target.name()),
    }
}

/// Guess a document format from a file extension.
pub fn format_from_ext(ext: &str) -> Option<Format> {
    use botw_utils::extensions::{AAMP_EXTS, BYML_EXTS, SARC_EXTS};

    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    if SARC_EXTS.contains(&ext.as_str()) {
        Some(Format::Sarc)
    } else if AAMP_EXTS.contains(&ext.as_str()) {
        Some(Format::Aamp)
    } else if BYML_EXTS.contains(&ext.as_str()) {
        Some(Format::Byml)
    } else if matches!(ext.as_str(), "msbt" | "smsbt" | "msyt") {
        Some(Format::Msbt)
    } else if matches!(ext.as_str(), "rsizetable" | "srsizetable" | "rstb") {
        Some(Format::Rstb)
    } else {
        None
    }
}

/// Whether a path is named like a text document rather than a game file.
fn looks_like_text(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "yml" | "yaml" | "json" | "txt" | "msyt"
            )
        })
        .unwrap_or(false)
}

/// Guess a format from YAML/JSON text.
pub fn sniff_text(text: &str) -> Option<Format> {
    let trimmed = text.trim_start();
    if trimmed.starts_with("!io") || trimmed.contains("\nparam_root:") {
        Some(Format::Aamp)
    } else if trimmed.contains("\ngroup_count:") || trimmed.starts_with("group_count:") {
        Some(Format::Msbt)
    } else if trimmed.starts_with('{') || trimmed.contains("\"name_map\"") {
        Some(Format::Rstb)
    } else if trimmed.starts_with('!')
        || trimmed.starts_with('-')
        || trimmed.starts_with('[')
        || trimmed.contains(": ")
    {
        Some(Format::Byml)
    } else {
        None
    }
}

pub struct Saved {
    pub output: PathBuf,
    pub bytes: usize,
    pub compressed: bool,
    pub rebuilt_archives: usize,
    pub verified_members: usize,
}

/// Write a document payload back. For addresses with `//` members the
/// containing archives are rebuilt innermost-first, verified, and then
/// recompressed when the outer file was Yaz0.
pub fn save_payload(
    store: &Store,
    opened: &Opened,
    payload: &[u8],
    output: Option<&str>,
) -> Result<Saved> {
    let target = store.output_path(Some(&opened.fs_path), output)?;
    if looks_like_text(&target) {
        bail!(
            "{} looks like a text file, but this writes a binary document; \
             give it the document's own extension, or use `convert` for text",
            target.display()
        );
    }
    let parts: Vec<&str> = opened.address.split("//").collect();
    if parts.len() == 1 {
        let bytes = if opened.outer_compressed {
            roead::yaz0::compress(payload)
        } else {
            payload.to_vec()
        };
        store.write(&target, &bytes)?;
        return Ok(Saved {
            output: target,
            bytes: bytes.len(),
            compressed: opened.outer_compressed,
            rebuilt_archives: 0,
            verified_members: 0,
        });
    }

    let outer = store.read_file(&opened.fs_path)?;
    let was_yaz0 = is_yaz0(&outer);
    let mut data = if was_yaz0 {
        roead::yaz0::decompress(outer.as_slice())
            .with_context(|| format!("bad Yaz0 data in {}", opened.fs_path.display()))?
    } else {
        outer.to_vec()
    };

    let members = &parts[1..];
    let mut archives: Vec<Vec<u8>> = Vec::with_capacity(members.len());
    for member in members {
        archives.push(data.clone());
        let bytes = sarc_member(&data, member)
            .with_context(|| format!("while reading {} from the archive", member))?;
        data = if is_yaz0(&bytes) {
            roead::yaz0::decompress(&bytes)
                .with_context(|| format!("bad Yaz0 data in member {member:?}"))?
        } else {
            bytes
        };
    }

    let mut current = payload.to_vec();
    let mut verified_members = 0;
    let mut rebuilt_archives = 0;
    for (index, member) in members.iter().enumerate().rev() {
        let rebuild = crate::sarc::write_member(&archives[index], member, &current, None)?;
        verified_members += rebuild.verified;
        rebuilt_archives += 1;
        current = rebuild.bytes;
    }

    let bytes = if was_yaz0 {
        roead::yaz0::compress(&current)
    } else {
        current
    };
    store.write(&target, &bytes)?;
    Ok(Saved {
        output: target,
        bytes: bytes.len(),
        compressed: was_yaz0,
        rebuilt_archives,
        verified_members,
    })
}
