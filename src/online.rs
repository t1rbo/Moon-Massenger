// SPDX-License-Identifier: MPL-2.0
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use crypto_box::{
    aead::{rand_core::RngCore, Aead, AeadCore, OsRng},
    Nonce, PublicKey, SalsaBox, SecretKey,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::mobile::validate_wire;

pub const MAX_CIPHERTEXT_BYTES: usize = 26_000;

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    pub username: String,
    pub public_key: String,
}

#[derive(Serialize, Deserialize)]
pub struct Registration {
    pub account: Account,
    pub token: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Envelope {
    pub id: String,
    pub from: String,
    pub to: String,
    pub nonce: String,
    pub ciphertext: String,
}

#[derive(Serialize, Deserialize)]
struct Plaintext {
    id: String,
    from: String,
    to: String,
    text: String,
}

pub fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn decode(value: &str) -> Result<Vec<u8>, &'static str> {
    URL_SAFE_NO_PAD.decode(value).map_err(|_| "Некорректный Base64")
}

pub fn decode_fixed<const N: usize>(value: &str) -> Result<[u8; N], &'static str> {
    decode(value)?.try_into().map_err(|_| "Некорректная длина поля")
}

pub fn random_value<const N: usize>() -> String {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    encode(&bytes)
}

pub fn fingerprint(key: &str) -> Result<String, &'static str> {
    let hash = Sha256::digest(decode_fixed::<32>(key)?);
    let hex: String = hash.iter().map(|value| format!("{value:02X}")).collect();
    Ok(hex.as_bytes().chunks(8).map(|chunk| std::str::from_utf8(chunk).unwrap())
        .collect::<Vec<_>>().join(" "))
}

pub fn new_secret() -> String {
    encode(&SecretKey::generate(&mut OsRng).to_bytes())
}

pub fn public_key(secret: &str) -> Result<String, &'static str> {
    Ok(encode(SecretKey::from(decode_fixed::<32>(secret)?).public_key().as_bytes()))
}

fn cipher(secret: &str, peer: &str) -> Result<SalsaBox, &'static str> {
    let secret = decode_fixed::<32>(secret)?;
    let peer = decode_fixed::<32>(peer)?;
    if x25519_dalek::x25519(secret, peer) == [0; 32] {
        return Err("Недействительный публичный ключ");
    }
    Ok(SalsaBox::new(&PublicKey::from(peer), &SecretKey::from(secret)))
}

pub fn encrypt(secret: &str, peer: &str, from: &str, to: &str, text: &str) -> Result<Envelope, &'static str> {
    validate_wire(text, false)?;
    let plaintext = Plaintext { id: random_value::<16>(), from: from.into(), to: to.into(), text: text.into() };
    let bytes = serde_json::to_vec(&plaintext).map_err(|_| "Ошибка кодирования")?;
    let nonce = SalsaBox::generate_nonce(&mut OsRng);
    let encrypted = cipher(secret, peer)?.encrypt(&nonce, bytes.as_slice())
        .map_err(|_| "Не удалось зашифровать сообщение")?;
    Ok(Envelope { id: plaintext.id, from: plaintext.from, to: plaintext.to, nonce: encode(&nonce), ciphertext: encode(&encrypted) })
}

pub fn decrypt(secret: &str, peer: &str, envelope: &Envelope) -> Result<String, &'static str> {
    let nonce = decode_fixed::<24>(&envelope.nonce)?;
    let bytes = cipher(secret, peer)?.decrypt(Nonce::from_slice(&nonce), decode(&envelope.ciphertext)?.as_slice())
        .map_err(|_| "Сообщение не прошло проверку подлинности")?;
    let body: Plaintext = serde_json::from_slice(&bytes).map_err(|_| "Некорректное сообщение")?;
    if body.id != envelope.id || body.from != envelope.from || body.to != envelope.to {
        return Err("Адреса или идентификатор сообщения не совпадают");
    }
    validate_wire(&body.text, false)?;
    Ok(body.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_audio_fragment_fits_server_envelope() {
        let (a,b) = (new_secret(),new_secret());
        let payload = format!("{}{}",crate::mobile::VOICE, "B".repeat(20_100));
        let enc = encrypt(&a,&public_key(&b).unwrap(),"alice","bob_1",&payload).unwrap();
        assert!(decode(&enc.ciphertext).unwrap().len() <= MAX_CIPHERTEXT_BYTES);
        assert!(serde_json::to_vec(&enc).unwrap().len() < 40 * 1024);
        assert_eq!(decrypt(&b,&public_key(&a).unwrap(),&enc).unwrap(),payload);
    }

    #[test]
    fn authenticates_message_and_endpoints() {
        let alice = new_secret();
        let bob = new_secret();
        let alice_pub = public_key(&alice).unwrap();
        let mut message = encrypt(&alice, &public_key(&bob).unwrap(), "alice", "bob_1", "Привет").unwrap();
        assert_eq!(decrypt(&bob, &alice_pub, &message).unwrap(), "Привет");
        assert!(decrypt(&new_secret(), &alice_pub, &message).is_err());
        message.from = "carol".into();
        assert!(decrypt(&bob, &alice_pub, &message).is_err());
    }
}
