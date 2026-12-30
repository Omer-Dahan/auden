//! The character sets of the uniform structure. Fields have a fixed width in characters, so
//! every file is decoded into `char`s before it is sliced.

const BOM: &[u8] = b"\xEF\xBB\xBF";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    Utf8,
    /// ISO-8859-8-i, code 1 of the header field.
    Iso8859_8,
    /// Code 2 of the header field.
    Cp862,
}

/// Hebrew bytes of either single byte set practically never form valid UTF-8, so a file
/// that does and is not plain ASCII is UTF-8 whatever its header says.
pub fn is_utf8(bytes: &[u8]) -> bool {
    bytes.starts_with(BOM) || (!bytes.is_ascii() && std::str::from_utf8(bytes).is_ok())
}

/// `None` when a byte has no meaning in the set.
pub fn decode(bytes: &[u8], charset: Charset) -> Option<String> {
    match charset {
        Charset::Utf8 => {
            let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
            std::str::from_utf8(bytes).ok().map(str::to_owned)
        }
        Charset::Iso8859_8 => bytes.iter().map(|&byte| iso_8859_8(byte)).collect(),
        Charset::Cp862 => bytes.iter().map(|&byte| cp862(byte)).collect(),
    }
}

fn hebrew(offset: u8) -> Option<char> {
    char::from_u32(0x05D0 + u32::from(offset))
}

fn iso_8859_8(byte: u8) -> Option<char> {
    match byte {
        0x00..=0x7F => Some(char::from(byte)),
        0xE0..=0xFA => hebrew(byte - 0xE0),
        0xAA => Some('×'),
        0xBA => Some('÷'),
        0xA0 | 0xA2..=0xBE => Some(char::from(byte)),
        0xDF => Some('‗'),
        0xFD => Some('\u{200E}'),
        0xFE => Some('\u{200F}'),
        _ => None,
    }
}

/// The Windows Hebrew code page. `None` for the bytes it leaves unassigned.
pub fn cp1255(byte: u8) -> Option<char> {
    let shifted = |base: u32, first: u8| char::from_u32(base + u32::from(byte - first));
    match byte {
        0x00..=0x7F => Some(char::from(byte)),
        0x80 => Some('€'),
        0x82 => Some('‚'),
        0x83 => Some('ƒ'),
        0x84 => Some('„'),
        0x85 => Some('…'),
        0x86 => Some('†'),
        0x87 => Some('‡'),
        0x88 => Some('ˆ'),
        0x89 => Some('‰'),
        0x8B => Some('‹'),
        0x91 => Some('\u{2018}'),
        0x92 => Some('\u{2019}'),
        0x93 => Some('\u{201C}'),
        0x94 => Some('\u{201D}'),
        0x95 => Some('•'),
        0x96 => Some('\u{2013}'),
        0x97 => Some('\u{2014}'),
        0x98 => Some('˜'),
        0x99 => Some('™'),
        0x9B => Some('›'),
        0xA4 => Some('₪'),
        0xAA => Some('×'),
        0xBA => Some('÷'),
        0xA0..=0xBF => Some(char::from(byte)),
        0xC0..=0xC9 => shifted(0x05B0, 0xC0),
        0xCB..=0xCF => shifted(0x05BB, 0xCB),
        0xD0..=0xD3 => shifted(0x05C0, 0xD0),
        0xD4..=0xD8 => shifted(0x05F0, 0xD4),
        0xE0..=0xFA => hebrew(byte - 0xE0),
        0xFD => Some('\u{200E}'),
        0xFE => Some('\u{200F}'),
        _ => None,
    }
}

fn cp862(byte: u8) -> Option<char> {
    match byte {
        0x00..=0x7F => Some(char::from(byte)),
        0x80..=0x9A => hebrew(byte - 0x80),
        0x9B => Some('¢'),
        0x9C => Some('£'),
        0x9D => Some('¥'),
        0x9E => Some('₧'),
        0x9F => Some('ƒ'),
        0xAB => Some('½'),
        0xAC => Some('¼'),
        0xF6 => Some('÷'),
        0xF8 => Some('°'),
        0xFF => Some('\u{A0}'),
        _ => None,
    }
}
