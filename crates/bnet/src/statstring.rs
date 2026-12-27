//! Character statstrings, the blob the client draws a character from, in the realm character
//! list and in chat. Layout from the client's two readers, `CharSel::sSaveFileParseSaveData` and
//! `ComCallback`'s channel user parser.

use crate::EncodeError;

/// Character status bits, shared with `MCP_CHARCREATE` and the save file.
pub const FLAG_HARDCORE: u16 = 0x04;
pub const FLAG_DIED: u16 = 0x08;
pub const FLAG_EXPANSION: u16 = 0x20;
pub const FLAG_LADDER: u16 = 0x40;
/// Bits 8..=12 hold the title progression (acts completed across difficulties).
pub const PROGRESSION_SHIFT: u16 = 8;
pub const PROGRESSION_MASK: u16 = 0x1f;

pub const APPEARANCE_LEN: usize = 11;
/// "Nothing here" in appearance fields; a zero byte would end the string.
pub const NO_APPEARANCE: u8 = 0xff;
/// Assassin; Amazon is 0.
const LAST_CLASS: u8 = 6;
const MAX_14_BIT: u16 = 0x3fff;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Character {
    /// Number of characters on the account, shown by the character screen.
    pub realm_character_count: u16,
    /// `MCP_CHARCREATE` class.
    pub class: u8,
    pub level: u8,
    pub flags: u16,
    /// Item graphic codes per body part.
    pub appearance: [u8; APPEARANCE_LEN],
    /// Colour transforms per body part.
    pub colors: [u8; APPEARANCE_LEN],
    pub guild_tag: Vec<u8>,
}

/// The blob, without its NUL.
pub fn character(character: &Character) -> Result<Vec<u8>, EncodeError> {
    let Character {
        realm_character_count,
        class,
        level,
        flags,
        appearance,
        colors,
        ref guild_tag,
    } = *character;
    if class > LAST_CLASS {
        return Err(EncodeError::Invalid("class"));
    }
    let mut out = Vec::with_capacity(33 + guild_tag.len());
    out.extend_from_slice(&encode_14(realm_character_count)?);
    out.extend_from_slice(&appearance);
    out.push(class + 1);
    out.extend_from_slice(&colors);
    out.push(level);
    out.extend_from_slice(&encode_14(flags)?);
    out.extend_from_slice(&encode_14(0)?);
    // The ladder season: the client shows "Ladder" for any value but 0xff and 0.
    out.push(if flags & FLAG_LADDER != 0 { 1 } else { 0xff });
    out.extend_from_slice(&[0xff, 0xff]);
    out.extend_from_slice(guild_tag);
    if out.contains(&0) {
        return Err(EncodeError::Invalid("statstring byte"));
    }
    Ok(out)
}

/// The statstring of a chat user: the product alone, or followed by
/// `realm,name,` and the character blob. `product` is one of the `bncs::PRODUCT_*` values.
pub fn chat(
    product: u32,
    realm_character: Option<(&str, &str, &Character)>,
) -> Result<Vec<u8>, EncodeError> {
    let mut out = product.to_le_bytes().to_vec();
    let Some((realm, name, blob)) = realm_character else {
        return Ok(out);
    };
    for part in [realm, name] {
        if !part.is_ascii() || part.contains([',', '\0']) {
            return Err(EncodeError::UnencodableText);
        }
        out.extend_from_slice(part.as_bytes());
        out.push(b',');
    }
    out.extend(character(blob)?);
    Ok(out)
}

/// 14 bits in two bytes, each with the high bit set so neither is zero
/// (`Fog::Save::WriteEncodedInt14Bit`).
fn encode_14(value: u16) -> Result<[u8; 2], EncodeError> {
    if value > MAX_14_BIT {
        return Err(EncodeError::Invalid("14-bit field"));
    }
    let [low, _] = value.to_le_bytes();
    let [high, _] = (value >> 7).to_le_bytes();
    Ok([low | 0x80, high | 0x80])
}
