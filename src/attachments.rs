// SPDX-License-Identifier: MPL-2.0
use crate::nearby::{Result, VaultKey};
use chacha20poly1305::{
    aead::{Aead, AeadCore, OsRng, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use std::io::{Read, Write};
use zeroize::Zeroizing;

pub const CHUNK: usize = 256 * 1024;

// Expected size and identifier come from the authenticated profile.
fn aad(id: &str, offset: u64, len: usize) -> String {
    format!("moon/file/v1/{id}/{offset}/{len}")
}

pub fn write_chunk(
    out: &mut impl Write,
    key: &VaultKey,
    id: &str,
    offset: u64,
    bytes: &[u8],
) -> Result<()> {
    let cipher = XChaCha20Poly1305::new_from_slice(&key[..]).unwrap();
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let data = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: bytes,
                aad: aad(id, offset, bytes.len()).as_bytes(),
            },
        )
        .map_err(|_| "Ошибка шифрования файла")?;
    out.write_all(&nonce)?;
    out.write_all(&data)?;
    Ok(())
}

pub fn encrypt(
    input: &mut impl Read,
    out: &mut impl Write,
    key: &VaultKey,
    id: &str,
    size: u64,
) -> Result<()> {
    let mut buf = Zeroizing::new(vec![0; CHUNK]);
    let mut offset = 0;
    loop {
        let len = (size - offset).min(CHUNK as u64) as usize;
        input.read_exact(&mut buf[..len])?;
        write_chunk(out, key, id, offset, &buf[..len])?;
        offset += len as u64;
        if offset == size {
            break;
        }
    }
    if input.read(&mut [0])? != 0 {
        return Err("Размер файла изменился".into());
    }
    Ok(())
}

pub fn decrypt(
    input: &mut impl Read,
    out: &mut impl Write,
    key: &VaultKey,
    id: &str,
    size: u64,
) -> Result<()> {
    let cipher = XChaCha20Poly1305::new_from_slice(&key[..]).unwrap();
    let mut offset = 0;
    loop {
        let len = (size - offset).min(CHUNK as u64) as usize;
        let mut nonce = XNonce::default();
        input.read_exact(&mut nonce)?;
        let mut data = vec![0; len + 16];
        input.read_exact(&mut data)?;
        let plain = Zeroizing::new(
            cipher
                .decrypt(
                    &nonce,
                    Payload {
                        msg: &data,
                        aad: aad(id, offset, len).as_bytes(),
                    },
                )
                .map_err(|_| "Не удалось проверить вложение")?,
        );
        out.write_all(&plain)?;
        offset += len as u64;
        if offset == size {
            break;
        }
    }
    if input.read(&mut [0])? != 0 {
        return Err("Повреждённое вложение".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_files() {
        let key = Zeroizing::new([7; 32]);
        for len in [0, 6, CHUNK, CHUNK * 2 + 3] {
            let data = vec![42; len];
            let mut bytes = vec![];
            let size = len as u64;
            encrypt(&mut &data[..], &mut bytes, &key, "a", size).unwrap();
            let mut result = vec![];
            decrypt(&mut &bytes[..], &mut result, &key, "a", size).unwrap();
            assert_eq!(result, data);
            let invalid =
                |b: &[u8], id| decrypt(&mut &b[..], &mut std::io::sink(), &key, id, size).is_err();
            assert!(invalid(&bytes, "b"));
            assert!(invalid(&bytes[1..], "a"));
            bytes.push(0);
            assert!(invalid(&bytes, "a"));
            bytes.pop();
            bytes[25] ^= 1;
            assert!(invalid(&bytes, "a"));
        }
    }
}
