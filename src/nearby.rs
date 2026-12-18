// SPDX-License-Identifier: MPL-2.0
use argon2::Argon2;
use chacha20poly1305::{
    aead::{Aead, AeadCore, OsRng},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use serde::{Deserialize, Serialize};
use snow::{Builder, HandshakeState, TransportState};
use std::{
    error::Error,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::Duration,
};
use zeroize::Zeroizing;

use crate::online::{decode, decode_fixed, encode, random_value};

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
pub type VaultKey = Zeroizing<[u8; 32]>;
pub const PORT: u16 = 48787;
const MAX_FRAME: usize = 27_000;
const NOISE: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Serialize, Deserialize)]
pub struct Invite {
    pub name: String,
    pub address: Ipv4Addr,
    pub key: String,
}

impl Invite {
    pub fn encode(&self) -> Result<String> {
        Ok(format!("moon1.{}", encode(&serde_json::to_vec(self)?)))
    }

    pub fn parse(value: &str) -> Result<Self> {
        let data = value.trim().strip_prefix("moon1.").ok_or("Некорректное приглашение Moon")?;
        if data.len() > 512 {
            return Err("Слишком длинное приглашение".into());
        }
        let invite: Self = serde_json::from_slice(&decode(data)?)?;
        crate::mobile::username(&invite.name)?;
        let key = decode_fixed::<32>(&invite.key)?;
        if !invite.address.is_private() || key == [0; 32] {
            return Err("Приглашение должно содержать локальный IPv4-адрес и действительный ключ".into());
        }
        Ok(invite)
    }
}

#[derive(Serialize, Deserialize)]
pub struct VaultFile {
    pub version: u8,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}

pub fn derive_key(password: &str, salt: &str) -> Result<VaultKey> {
    let mut key = Zeroizing::new([0; 32]);
    Argon2::default().hash_password_into(password.as_bytes(), &decode_fixed::<16>(salt)?, key.as_mut())
        .map_err(|_| "Не удалось получить ключ хранилища")?;
    Ok(key)
}

pub fn seal(key: &VaultKey, salt: &str, plaintext: &[u8]) -> Result<VaultFile> {
    let cipher = XChaCha20Poly1305::new_from_slice(&key[..]).map_err(|_| "Некорректный ключ хранилища")?;
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ciphertext = cipher.encrypt(&nonce, plaintext).map_err(|_| "Ошибка шифрования хранилища")?;
    Ok(VaultFile { version: 1, salt: salt.into(), nonce: encode(&nonce), ciphertext: encode(&ciphertext) })
}

pub fn unseal(key: &VaultKey, vault: &VaultFile) -> Result<Zeroizing<Vec<u8>>> {
    if vault.version != 1 {
        return Err("Неподдерживаемая версия хранилища".into());
    }
    let cipher = XChaCha20Poly1305::new_from_slice(&key[..]).map_err(|_| "Некорректный ключ хранилища")?;
    let nonce = decode_fixed::<24>(&vault.nonce)?;
    let plaintext = cipher.decrypt(XNonce::from_slice(&nonce), decode(&vault.ciphertext)?.as_slice())
        .map_err(|_| "Неверная парольная фраза или повреждённое хранилище")?;
    Ok(Zeroizing::new(plaintext))
}

fn write_frame(stream: &mut TcpStream, bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() || bytes.len() > MAX_FRAME {
        return Err("Недопустимый размер кадра".into());
    }
    stream.write_all(&(bytes.len() as u16).to_be_bytes())?;
    stream.write_all(bytes)?;
    Ok(())
}

fn read_frame(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut length = [0; 2];
    stream.read_exact(&mut length)?;
    let length = usize::from(u16::from_be_bytes(length));
    if !(1..=MAX_FRAME).contains(&length) {
        return Err("Недопустимый размер кадра".into());
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn configure(stream: &TcpStream) -> Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    Ok(())
}

fn builder(secret: &[u8; 32]) -> Result<Builder<'_>> {
    Ok(Builder::new(NOISE.parse()?).prologue(b"Moon nearby v1")?.local_private_key(secret)?)
}

fn send_handshake(stream: &mut TcpStream, handshake: &mut HandshakeState) -> Result<()> {
    let mut output = [0; 256];
    let length = handshake.write_message(&[], &mut output)?;
    write_frame(stream, &output[..length])
}

fn read_handshake(stream: &mut TcpStream, handshake: &mut HandshakeState) -> Result<()> {
    if handshake.read_message(&read_frame(stream)?, &mut [])? != 0 {
        return Err("Неожиданные данные рукопожатия".into());
    }
    Ok(())
}

fn send_encrypted(stream: &mut TcpStream, state: &mut TransportState, bytes: &[u8]) -> Result<()> {
    let mut output = vec![0; MAX_FRAME];
    let length = state.write_message(bytes, &mut output)?;
    write_frame(stream, &output[..length])
}

fn read_encrypted(stream: &mut TcpStream, state: &mut TransportState) -> Result<Zeroizing<Vec<u8>>> {
    let mut output = Zeroizing::new(vec![0; MAX_FRAME]);
    let length = state.read_message(&read_frame(stream)?, &mut output)?;
    output.truncate(length);
    Ok(output)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Packet {
    pub id: String,
    pub text: String,
}

impl Packet {
    pub fn new(text: String) -> Result<Self> {
        crate::mobile::validate_wire(&text, true)?;
        Ok(Self { id: random_value::<16>(), text })
    }
}

pub fn send(secret: &str, peer: &Invite, packet: &Packet) -> Result<()> {
    send_to(secret, &peer.key, SocketAddr::from((peer.address, PORT)), packet)
}

fn send_to(secret: &str, key: &str, address: SocketAddr, packet: &Packet) -> Result<()> {
    let secret = Zeroizing::new(decode_fixed::<32>(secret)?);
    let key = decode_fixed::<32>(key)?;
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
    configure(&stream)?;
    let mut handshake = builder(&secret)?.remote_public_key(&key)?.build_initiator()?;
    send_handshake(&mut stream, &mut handshake)?;
    read_handshake(&mut stream, &mut handshake)?;
    let mut transport = handshake.into_transport_mode()?;
    let bytes = Zeroizing::new(serde_json::to_vec(packet)?);
    if bytes.len() > MAX_FRAME - 16 {
        // A binary length header cannot be mistaken for a JSON packet.
        let mut header = [0u8; 5];
        header[1..].copy_from_slice(&(bytes.len() as u32).to_be_bytes());
        send_encrypted(&mut stream, &mut transport, &header)?;
        for part in bytes.chunks(MAX_FRAME - 16) {
            send_encrypted(&mut stream, &mut transport, part)?;
        }
    } else {
        send_encrypted(&mut stream, &mut transport, &bytes)?;
    }
    if read_encrypted(&mut stream, &mut transport)?.as_slice() != packet.id.as_bytes() {
        return Err("Нет подтверждения доставки".into());
    }
    Ok(())
}

pub fn receive(
    mut stream: TcpStream,
    secret: &str,
    trusted: impl FnOnce(&str) -> bool,
    persist: impl FnOnce(&str, Packet) -> Result<()>,
) -> Result<()> {
    configure(&stream)?;
    let secret = Zeroizing::new(decode_fixed::<32>(secret)?);
    let mut handshake = builder(&secret)?.build_responder()?;
    read_handshake(&mut stream, &mut handshake)?;
    let peer = encode(handshake.get_remote_static().ok_or("Нет ключа собеседника")?);
    if !trusted(&peer) {
        return Err("Контакт не добавлен".into());
    }
    send_handshake(&mut stream, &mut handshake)?;
    let mut transport = handshake.into_transport_mode()?;
    let mut bytes = read_encrypted(&mut stream, &mut transport)?;
    if bytes.len() == 5 && bytes[0] == 0 {
        let size = u32::from_be_bytes(bytes[1..].try_into()?) as usize;
        if !(MAX_FRAME - 15..=crate::mobile::VOICE_LIMIT + 100).contains(&size) {
            return Err("Недопустимый размер записи".into());
        }
        bytes = Zeroizing::new(Vec::with_capacity(size));
        while bytes.len() < size {
            let part = read_encrypted(&mut stream, &mut transport)?;
            if part.len() != (size - bytes.len()).min(MAX_FRAME - 16) {
                return Err("Неполная запись".into());
            }
            bytes.extend_from_slice(&part);
        }
    }
    let packet: Packet = serde_json::from_slice(&bytes)?;
    decode_fixed::<16>(&packet.id)?;
    crate::mobile::validate_wire(&packet.text, true)?;
    let id = packet.id.clone();
    persist(&peer, packet)?;
    send_encrypted(&mut stream, &mut transport, id.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_rejects_wrong_key_and_modified_ciphertext() {
        let salt = random_value::<16>();
        let key = derive_key("test password 123", &salt).unwrap();
        let wrong = derive_key("wrong password 123", &salt).unwrap();
        let mut vault = seal(&key, &salt, b"private").unwrap();
        assert_eq!(&**unseal(&key, &vault).unwrap(), b"private");
        assert!(unseal(&wrong, &vault).is_err());
        let mut bytes = decode(&vault.ciphertext).unwrap();
        bytes[0] ^= 1;
        vault.ciphertext = encode(&bytes);
        assert!(unseal(&key, &vault).is_err());
    }

    #[test]
    fn voice_crosses_multiple_authenticated_frames() {
        let (a,b) = (crate::online::new_secret(),crate::online::new_secret());
        let key = crate::online::public_key(&b).unwrap();
        let sender = crate::online::public_key(&a).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let text = format!("{}{}",crate::mobile::VOICE,"X".repeat(640_000));
        let packet = Packet::new(text.clone()).unwrap();
        let thread = std::thread::spawn(move || {
            receive(listener.accept().unwrap().0,&b,|peer| peer==sender,|_,p|{
                assert_eq!(p.text,text);
                Ok(())
            }).unwrap();
        });
        send_to(&a,&key,addr,&packet).unwrap();
        thread.join().unwrap();
    }

    #[test]
    fn noise_requires_a_trusted_sender_before_accepting_text() {
        use crate::online::{new_secret, public_key};
        use std::net::TcpListener;

        let alice = new_secret();
        let bob = new_secret();
        let bob_key = public_key(&bob).unwrap();
        let alice_key = public_key(&alice).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (untrusted, _) = listener.accept().unwrap();
            assert!(receive(untrusted, &bob, |key| key == alice_key, |_, _| {
                panic!("An untrusted sender must not reach the message store")
            }).is_err());
            let (trusted, _) = listener.accept().unwrap();
            receive(trusted, &bob, |key| key == alice_key, |_, packet| {
                assert_eq!(packet.text, "Привет");
                Ok(())
            }).unwrap();
        });
        let packet = Packet::new("Привет".into()).unwrap();
        assert!(send_to(&new_secret(), &bob_key, address, &packet).is_err());
        send_to(&alice, &bob_key, address, &packet).unwrap();
        server.join().unwrap();
    }
}
