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

pub const VOICE: &str = "~moon.audio.1/";
pub const CALL: &str = "~moon.call.1/";
pub const VOICE_LIMIT: usize = 700_000;

// Media uses a restricted ASCII alphabet so JSON escaping cannot inflate frames.
pub fn validate_wire(text: &str, nearby: bool) -> Result<(), &'static str> {
    let (body, limit) = if let Some(body) = text.strip_prefix(VOICE) {
        (body, if nearby { VOICE_LIMIT } else { 21_000 })
    } else if let Some(body) = text.strip_prefix(CALL) {
        (body, 16_000)
    } else {
        return validate_message("text", text);
    };
    if !body.is_empty() && text.len() <= limit && body.bytes().all(|b|
        b.is_ascii_alphanumeric() || b":+/=_-".contains(&b)) {
        Ok(())
    } else {
        Err("Некорректные аудиоданные")
    }
}

pub fn validate_message(kind: &str, text: &str) -> Result<(), &'static str> {
    match kind {
        "voice" if text.starts_with(VOICE) => validate_wire(text, true),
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
    fn audio_bounds_are_separate_from_text() {
        let long = format!("{VOICE}{}", "A".repeat(60_000));
        assert!(validate_message("voice", &long).is_ok());
        assert!(validate_message("text", &long).is_err());
        assert!(validate_wire(&long, false).is_err());
        assert!(validate_wire(&format!("{CALL}{}", "a".repeat(16001)), true).is_err());
        assert!(validate_wire(&format!("{VOICE}bad!"), true).is_err());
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
