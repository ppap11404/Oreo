//! Packages Lua source into the simulation sandbox's Lua interpreter guest.

pub const MAX_SOURCE_BYTES: usize = 65_536;
const TEMPLATE: &[u8] = include_bytes!("../../../wasm-ext/lua/rules.wasm");
const MARKER: &[u8; 24] = b"VERA20K_LUA_SOURCE_V1!!\0";

pub fn package(source: &[u8]) -> Result<Vec<u8>, String> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(format!("rules.lua exceeds {MAX_SOURCE_BYTES} bytes"));
    }
    let text = std::str::from_utf8(source).map_err(|_| "rules.lua must be UTF-8")?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Err("rules.lua is empty".into());
    }
    let mut offsets = TEMPLATE
        .windows(MARKER.len())
        .enumerate()
        .filter_map(|(offset, bytes)| (bytes == MARKER).then_some(offset + MARKER.len()));
    let start = offsets.next().ok_or("Lua guest has no source slot")?;
    if offsets.next().is_some() {
        return Err("Lua guest has duplicate source slots".into());
    }
    let mut bytes = TEMPLATE.to_vec();
    let (length, slot) = bytes
        .get_mut(start..start + 4 + MAX_SOURCE_BYTES)
        .ok_or("Lua guest source slot is truncated")?
        .split_at_mut(4);
    if length != [0; 4] || slot.iter().any(|&byte| byte != b'Z') {
        return Err("Lua guest source slot is malformed".into());
    }
    length.copy_from_slice(&(text.len() as u32).to_le_bytes());
    slot.fill(0);
    slot[..text.len()].copy_from_slice(text.as_bytes());
    Ok(bytes)
}
