use roead::Endian;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Byml,
    Aamp,
    Sarc,
    Msbt,
    Rstb,
    Binary,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Byml => "byml",
            Format::Aamp => "aamp",
            Format::Sarc => "sarc",
            Format::Msbt => "msbt",
            Format::Rstb => "rstb",
            Format::Binary => "binary",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Sniffed {
    pub format: Format,
    pub endian: Option<Endian>,
    /// BYML version, when the document is BYML.
    pub version: Option<u16>,
}

impl Sniffed {
    pub fn binary() -> Self {
        Self {
            format: Format::Binary,
            endian: None,
            version: None,
        }
    }
}

pub fn is_yaz0(data: &[u8]) -> bool {
    data.starts_with(b"Yaz0")
}

/// Locate a SARC signature. Returns the offset of the `SARC` magic.
/// Some archives carry a small prefix, as seen in the wild.
pub fn sarc_offset(data: &[u8]) -> Option<usize> {
    if data.len() >= 4 && &data[..4] == b"SARC" {
        return Some(0);
    }
    for offset in [0x10usize, 0x11] {
        if data.len() >= offset + 4 && &data[offset..offset + 4] == b"SARC" {
            return Some(offset);
        }
    }
    None
}

pub fn sniff(data: &[u8]) -> Sniffed {
    if data.starts_with(b"AAMP") {
        return Sniffed {
            format: Format::Aamp,
            endian: Some(Endian::Little),
            version: None,
        };
    }
    if data.len() >= 4 && (data.starts_with(b"BY") || data.starts_with(b"YB")) {
        let endian = if data.starts_with(b"BY") {
            Endian::Big
        } else {
            Endian::Little
        };
        let version = match endian {
            Endian::Big => u16::from_be_bytes([data[2], data[3]]),
            Endian::Little => u16::from_le_bytes([data[2], data[3]]),
        };
        if (1..=7).contains(&version) {
            return Sniffed {
                format: Format::Byml,
                endian: Some(endian),
                version: Some(version),
            };
        }
    }
    if let Some(offset) = sarc_offset(data) {
        let endian = if data.len() >= offset + 8 {
            match &data[offset + 6..offset + 8] {
                [0xFE, 0xFF] => Some(Endian::Big),
                [0xFF, 0xFE] => Some(Endian::Little),
                _ => None,
            }
        } else {
            None
        };
        return Sniffed {
            format: Format::Sarc,
            endian,
            version: None,
        };
    }
    if data.starts_with(b"MsgStdBn") {
        let endian = if data.len() >= 10 {
            match &data[8..10] {
                [0xFE, 0xFF] => Some(Endian::Big),
                [0xFF, 0xFE] => Some(Endian::Little),
                _ => None,
            }
        } else {
            None
        };
        return Sniffed {
            format: Format::Msbt,
            endian,
            version: data
                .get(4..6)
                .map(|b| u16::from_le_bytes([b[0], b[1]])),
        };
    }
    if data.starts_with(b"RSTB")
        || (data.starts_with(b"Yaz0") && data.len() > 0x20 && &data[0x11..0x15] == b"RSTB")
    {
        return Sniffed {
            format: Format::Rstb,
            endian: None,
            version: None,
        };
    }
    Sniffed::binary()
}
