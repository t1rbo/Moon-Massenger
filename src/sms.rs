// SPDX-License-Identifier: MPL-2.0
use chacha20poly1305::{
    aead::{Aead, AeadCore, OsRng, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::x25519;
use zeroize::Zeroizing;

use crate::online::{decode, decode_fixed, encode, public_key};

const PREFIX: &str = "MOON1:";
const NONCE_BYTES: usize = 24;
const TAG_BYTES: usize = 16;
pub const MAX_SMS_CHARS: usize = 120;
pub const MAX_TEXT_BYTES: usize = (MAX_SMS_CHARS - PREFIX.len()) * 3 / 4 - NONCE_BYTES - TAG_BYTES;

type Result<T> = std::result::Result<T, &'static str>;

fn cipher(secret: &str, peer: &str, incoming: bool) -> Result<(XChaCha20Poly1305, [u8; 64])> {
    let own = decode_fixed::<32>(&public_key(secret)?)?;
    let peer = decode_fixed::<32>(peer)?;
    let shared = Zeroizing::new(x25519(decode_fixed::<32>(secret)?, peer));
    if *shared == [0; 32] || own == peer {
        return Err("Недействительный ключ получателя.");
    }
    let (from, to) = if incoming { (peer, own) } else { (own, peer) };
    let mut addresses = [0; 64];
    addresses[..32].copy_from_slice(&from);
    addresses[32..].copy_from_slice(&to);
    let mut key = Zeroizing::new([0; 32]);
    Hkdf::<Sha256>::new(Some(b"Moon SMS v1"), &shared[..])
        .expand(&addresses, &mut key[..])
        .map_err(|_| "Не удалось получить ключ SMS.")?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key[..]).map_err(|_| "Не удалось получить ключ SMS.")?;
    Ok((cipher, addresses))
}

pub fn encrypt(secret: &str, recipient: &str, text: &str) -> Result<String> {
    if text.trim().is_empty() {
        return Err("Введите текст для SMS.");
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err("Сократите текст. После шифрования он не помещается в одну SMS.");
    }
    let (cipher, addresses) = cipher(secret, recipient, false)?;
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let encrypted = cipher.encrypt(&nonce, Payload { msg: text.as_bytes(), aad: &addresses })
        .map_err(|_| "Не удалось зашифровать SMS.")?;
    let mut packet = nonce.to_vec();
    packet.extend_from_slice(&encrypted);
    let code = format!("{PREFIX}{}", encode(&packet));
    if code.len() > MAX_SMS_CHARS {
        return Err("Сократите текст. После шифрования он не помещается в одну SMS.");
    }
    Ok(code)
}

pub fn decrypt(secret: &str, sender: &str, code: &str) -> Result<(String, String)> {
    let code = code.trim();
    if code.len() > MAX_SMS_CHARS {
        return Err("Код превышает лимит одной SMS.");
    }
    let bytes = decode(code.strip_prefix(PREFIX).ok_or("Вставьте код SMS Moon целиком.")?)?;
    if bytes.len() <= NONCE_BYTES + TAG_BYTES {
        return Err("Код SMS неполный.");
    }
    let (nonce, encrypted) = bytes.split_at(NONCE_BYTES);
    let (cipher, addresses) = cipher(secret, sender, true)?;
    let plain = cipher.decrypt(XNonce::from_slice(nonce), Payload { msg: encrypted, aad: &addresses })
        .map_err(|_| "Не удалось проверить SMS. Проверьте контакт и код.")?;
    let text = String::from_utf8(plain).map_err(|_| "Некорректный текст SMS.")?;
    Ok((encode(nonce), text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::{new_secret, public_key};

    #[test]
    fn fits_one_sms_and_checks_utf8_bytes() {
        let from = new_secret();
        let to = public_key(&new_secret()).unwrap();
        let text = format!("{}a", "я".repeat(MAX_TEXT_BYTES / 2));
        let code = encrypt(&from, &to, &text).unwrap();
        assert_eq!(code.len(), MAX_SMS_CHARS);
        assert!(code.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b)));
        assert!(encrypt(&from, &to, &(text + "я")).is_err());
    }

    #[test]
    fn authenticates_direction_and_detects_tampering() {
        let from = new_secret();
        let to = new_secret();
        let from_key = public_key(&from).unwrap();
        let to_key = public_key(&to).unwrap();
        let code = encrypt(&from, &to_key, "Привет").unwrap();
        assert_eq!(decrypt(&to, &from_key, &code).unwrap().1, "Привет");
        assert!(decrypt(&from, &to_key, &code).is_err());
        assert!(decrypt(&new_secret(), &from_key, &code).is_err());
        let mut bytes = decode(code.strip_prefix(PREFIX).unwrap()).unwrap();
        bytes[NONCE_BYTES] ^= 1;
        assert!(decrypt(&to, &from_key, &format!("{PREFIX}{}", encode(&bytes))).is_err());
    }
}
