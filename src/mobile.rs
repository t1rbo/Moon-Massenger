// SPDX-License-Identifier: MPL-2.0
use crate::MAX_MESSAGE_BYTES;

pub const STICKERS: [&str; 10] = ["🌙", "✨", "🪐", "👀", "🤍", "🚀", "🌙💤", "🪐💫", "💜✨", "🚀🌟"];

pub fn username(value: &str) -> Result<String, &'static str> {
    let value = value.trim();
    let value = value.strip_prefix('@').unwrap_or(value);
    if !(5..=24).contains(&value.len())
        || !value.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || !value.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err("Юзернейм: 5–24 символа латиницей, цифры и _. Начните с буквы.");
    }
    Ok(value.to_ascii_lowercase())
}

pub fn validate_message(kind: &str, text: &str) -> Result<(), &'static str> {
    match kind {
        "text" if !text.trim().is_empty() && text.len() <= MAX_MESSAGE_BYTES => Ok(()),
        "text" => Err("Введите сообщение до 4096 байт UTF‑8."),
        "sticker" if STICKERS.contains(&text) => Ok(()),
        _ => Err("Тип сообщения или стикер не поддерживается."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_usernames_and_rejects_lookalikes() {
        assert_eq!(username(" @Moon_42 ").unwrap(), "moon_42");
        assert!(username("mооn_42").is_err());
        assert!(username("_moon42").is_err());
    }

    #[test]
    fn validates_stickers_and_text_separately() {
        for id in STICKERS { assert!(validate_message("sticker", id).is_ok()); }
        assert!(validate_message("sticker", "https://example.org/file.svg").is_err());
        assert!(validate_message("sticker", "hello").is_err());
        assert!(validate_message("text", "  ").is_err());
        assert!(validate_message("gif", "untrusted URL").is_err());
    }
}
