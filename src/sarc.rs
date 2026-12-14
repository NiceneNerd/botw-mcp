//! Safe SARC member replacement.
//!
//! Every repack is verified member by member before it is handed back: if a
//! member other than the one being changed comes out different, the rebuild is
//! discarded rather than written.

use anyhow::{Context, Result, bail};
use roead::sarc::{Sarc, SarcWriter};

use crate::sniff::{is_yaz0, sarc_offset};

pub struct Rebuild {
    /// Whole archive, including any prefix the original carried.
    pub bytes: Vec<u8>,
    /// Members proven byte-identical to the original.
    pub verified: usize,
    /// Whether the replaced member stays Yaz0-compressed.
    pub member_compressed: bool,
    pub member_name: String,
    pub endian: roead::Endian,
    pub prefix_len: usize,
}

fn open(data: &[u8]) -> Result<(usize, Sarc<'_>)> {
    let offset = sarc_offset(data).context("not a SARC archive (no SARC signature)")?;
    let sarc = Sarc::new(&data[offset..]).context("the SARC table could not be parsed")?;
    Ok((offset, sarc))
}

/// Find a member by name, ignoring the leading slash and case (BOTW archives
/// are inconsistent about both).
pub fn find_member<'s, 'a>(sarc: &'s Sarc<'a>, name: &str) -> Option<(String, &'s [u8])> {
    use crate::resolve::same_member;

    sarc.files().find_map(|file| {
        let file_name = file.name()?;
        same_member(file_name, name).then(|| (file_name.to_owned(), file.data()))
    })
}

/// Replace (or add) a member. `payload` is the uncompressed member content; an
/// existing compressed member stays compressed, and a new member is compressed
/// when its on-disk name starts with an `s` extension or `compress` is set.
pub fn write_member(
    data: &[u8],
    member: &str,
    payload: &[u8],
    compress_new: Option<bool>,
) -> Result<Rebuild> {
    let (offset, sarc) = open(data)?;
    let endian = sarc.endian();
    let existing = find_member(&sarc, member);
    let added = existing.is_none();
    let (name, compress) = match existing {
        Some((name, current)) => (name, is_yaz0(current)),
        None => {
            let name = new_member_name(&sarc, member);
            let compress = compress_new.unwrap_or_else(|| name_looks_compressed(&name));
            (name, compress)
        }
    };
    let stored = if compress {
        roead::yaz0::compress(payload)
    } else {
        payload.to_vec()
    };

    let mut writer = SarcWriter::from_sarc(&sarc);
    writer.files.insert(name.clone(), stored);
    let archive = writer.to_binary();
    let verified = verify(&sarc, &archive, &name, added)?;

    let mut bytes = archive;
    if offset > 0 {
        let mut whole = data[..offset].to_vec();
        whole.extend_from_slice(&bytes);
        bytes = whole;
    }

    Ok(Rebuild {
        bytes,
        verified,
        member_compressed: compress,
        member_name: name,
        endian,
        prefix_len: offset,
    })
}

/// Member names in a BOTW archive start with `/`; new ones follow suit.
fn new_member_name(sarc: &Sarc<'_>, member: &str) -> String {
    let leading_slash = sarc
        .files()
        .filter_map(|file| file.name().map(|name| name.starts_with('/')))
        .next()
        .unwrap_or(false);
    let trimmed = member.trim_start_matches('/');
    if leading_slash {
        format!("/{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

fn name_looks_compressed(name: &str) -> bool {
    let Some(dot) = name.rfind('.') else {
        return false;
    };
    let ext = &name[dot + 1..];
    ext.starts_with('s') && !matches!(ext, "sarc" | "stats" | "stera")
}

fn verify(original: &Sarc<'_>, rebuilt: &[u8], changed: &str, added: bool) -> Result<usize> {
    let rebuilt = Sarc::new(rebuilt).context("the rebuilt archive does not parse")?;
    if added {
        if find_member(&rebuilt, changed).is_none() {
            bail!("repack lost the new member {changed:?}; nothing was written");
        }
    } else if rebuilt.len() != original.len() {
        bail!(
            "repack produced {} members instead of {}; nothing was written",
            rebuilt.len(),
            original.len()
        );
    }
    let mut verified = 0;
    for file in original.files() {
        let Some(name) = file.name() else {
            continue;
        };
        if name == changed {
            continue;
        }
        let Some((_, data)) = find_member(&rebuilt, name) else {
            bail!("repack lost member {name:?}; nothing was written");
        };
        if data != file.data() {
            bail!("repack changed member {name:?} unexpectedly; nothing was written");
        }
        verified += 1;
    }
    Ok(verified)
}

/// List members with their stored bytes and compression state.
/// An archive member as listed: name, stored size, and whether it is Yaz0.
pub type Member = (String, usize, bool);

/// Endianness, prefix length, and members of an archive.
pub type Members = (roead::Endian, usize, Vec<Member>);

pub fn list_members(data: &[u8]) -> Result<Members> {
    let (offset, sarc) = open(data)?;
    let members = sarc
        .files()
        .map(|file| {
            let name = file
                .name()
                .map(|name| name.trim_start_matches('/').to_owned())
                .unwrap_or_else(|| format!("<unnamed:{}>", file.index()));
            (name, file.data().len(), is_yaz0(file.data()))
        })
        .collect();
    Ok((sarc.endian(), offset, members))
}
