// SPDX-License-Identifier: MPL-2.0
use moon::{
    nearby::{self, Invite, Packet, VaultFile, VaultKey, PORT},
    online::{encode, new_secret, public_key, random_value},
};
use qrcode::{render::svg, QrCode};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tauri::State;
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use crate::{error, Result};

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    packet: Packet,
    mine: bool,
    delivered: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Contact {
    invite: Invite,
    messages: Vec<Entry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Data {
    name: String,
    secret: String,
    contacts: Vec<Contact>,
}

struct Session {
    id: String,
    salt: String,
    key: VaultKey,
    address: Option<Ipv4Addr>,
    data: Data,
    sending: bool,
    signals: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct Nearby {
    file: PathBuf,
    session: Arc<Mutex<Option<Session>>>,
}

#[derive(Serialize)]
pub struct View {
    exists: bool,
    name: Option<String>,
    invite: Option<String>,
    qr: Option<String>,
    contacts: Vec<Contact>,
}

impl Nearby {
    pub fn new(root: PathBuf) -> Self {
        Self { file: root.join("nearby-vault.json"), session: Arc::new(Mutex::new(None)) }
    }

    fn view(&self) -> Result<View> {
        let state = self.session.lock().map_err(error)?;
        let Some(session) = state.as_ref() else {
            return Ok(View { exists: self.file.exists(), name: None, invite: None, qr: None, contacts: Vec::new() });
        };
        let Some(address) = session.address else {
            return Ok(View { exists: true, name: Some(session.data.name.clone()), invite: None,
                qr: None, contacts: session.data.contacts.clone() });
        };
        let invitation = Invite {
            name: session.data.name.clone(),
            address,
            key: public_key(&session.data.secret)?.into(),
        }.encode().map_err(error)?;
        let svg = QrCode::new(invitation.as_bytes()).map_err(error)?.render::<svg::Color>()
            .min_dimensions(240, 240).build();
        Ok(View { exists: true, name: Some(session.data.name.clone()), invite: Some(invitation),
            qr: Some(svg), contacts: session.data.contacts.clone() })
    }
}

fn save(file: &Path, session: &Session, data: &Data) -> Result<()> {
    let plaintext = Zeroizing::new(serde_json::to_vec(data).map_err(error)?);
    let vault = nearby::seal(&session.key, &session.salt, plaintext.as_slice()).map_err(error)?;
    let mut pending = NamedTempFile::new_in(file.parent().ok_or("Папка хранилища недоступна")?).map_err(error)?;
    serde_json::to_writer(pending.as_file_mut(), &vault).map_err(error)?;
    pending.as_file().sync_all().map_err(error)?;
    pending.persist(file).map_err(error)?;
    Ok(())
}

fn listen(nearby: Nearby, listener: TcpListener, id: String) {
    loop {
        let Ok(state) = nearby.session.lock() else { return };
        let Some(session) = state.as_ref().filter(|s| s.id == id) else { return };
        let secret = Zeroizing::new(session.data.secret.clone());
        drop(state);
        let (stream, remote) = match listener.accept() {
            Ok(accepted) => accepted,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(150));
                continue;
            }
            Err(_) => return,
        };
        if !matches!(remote.ip(), std::net::IpAddr::V4(ip) if ip.is_private()) {
            continue;
        }
        let _ = nearby::receive(
            stream, secret.as_str(),
            |key| nearby.session.lock().ok().is_some_and(|state| state.as_ref().is_some_and(|s| {
                s.id == id && s.data.contacts.iter().any(|c| c.invite.key == key)
            })),
            |key, packet| {
                let mut state = nearby.session.lock().map_err(|_| "Хранилище недоступно")?;
                let session = state.as_mut().filter(|s| s.id == id).ok_or("Хранилище закрыто")?;
                if packet.text.starts_with(moon::mobile::CALL) {
                    if session.signals.len() >= 32 { session.signals.remove(0); }
                    session.signals.push((key.into(), packet.text));
                    return Ok(());
                }
                let mut data = session.data.clone();
                let contact = data.contacts.iter_mut().find(|c| c.invite.key == key).ok_or("Контакт не добавлен")?;
                if !contact.messages.iter().any(|entry| !entry.mine && entry.packet.id == packet.id) {
                    contact.messages.push(Entry { packet, mine: false, delivered: true });
                    save(&nearby.file, session, &data)?;
                    session.data = data;
                }
                Ok(())
            },
        );
    }
}

fn unlock(nearby: Nearby, password: Zeroizing<String>, name: String, address: String) -> Result<View> {
    let ip = if address.trim().is_empty() {
        None
    } else {
        let ip: Ipv4Addr = address.trim().parse().map_err(|_| "Введите IPv4-адрес телефона в Wi‑Fi сети")?;
        if !ip.is_private() {
            return Err("Нужен частный IPv4-адрес телефона в Wi‑Fi сети".into());
        }
        Some(ip)
    };
    let mut state = nearby.session.lock().map_err(error)?;
    if state.is_some() {
        return Err("Хранилище уже открыто".into());
    }
    let file = match fs::read(&nearby.file) {
        Ok(bytes) => Some(serde_json::from_slice::<VaultFile>(&bytes).map_err(error)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(error(err)),
    };
    if password.len() > 1024 || (file.is_none() && password.chars().count() < 12) {
        return Err("Задайте парольную фразу длиной не менее 12 символов (до 1024 байт)".into());
    }
    let salt = file.as_ref().map(|v| v.salt.clone()).unwrap_or_else(random_value::<16>);
    let key = nearby::derive_key(password.as_str(), &salt).map_err(error)?;
    let data = match &file {
        Some(vault) => serde_json::from_slice(&nearby::unseal(&key, vault).map_err(error)?).map_err(error)?,
        None => Data { name: moon::mobile::username(&name)?, secret: new_secret(), contacts: Vec::new() },
    };
    let listener = ip.map(|ip| -> Result<_> {
        let listener = TcpListener::bind((ip, PORT)).map_err(|_| "Не удалось открыть Wi‑Fi адрес. Проверьте адрес и повторите попытку.")?;
        listener.set_nonblocking(true).map_err(error)?;
        Ok(listener)
    }).transpose()?;
    let id = random_value::<16>();
    let session = Session { id: id.clone(), salt, key, address: ip, data, sending: false, signals: Vec::new() };
    if file.is_none() {
        save(&nearby.file, &session, &session.data)?;
    }
    *state = Some(session);
    drop(state);
    if let Some(listener) = listener {
        let listener_state = nearby.clone();
        if let Err(err) = thread::Builder::new().spawn(move || listen(listener_state, listener, id)) {
            nearby.session.lock().map_err(error)?.take();
            return Err(error(err));
        }
    }
    nearby.view()
}

#[tauri::command]
pub fn nearby_status(state: State<'_, Nearby>) -> Result<View> {
    state.view()
}

#[tauri::command]
pub async fn nearby_unlock(state: State<'_, Nearby>, password: String, name: String, address: String) -> Result<View> {
    let nearby = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || unlock(nearby, Zeroizing::new(password), name, address))
        .await.map_err(error)?
}

#[tauri::command]
pub fn nearby_lock(state: State<'_, Nearby>) -> Result<()> {
    state.session.lock().map_err(error)?.take();
    Ok(())
}

#[tauri::command]
pub fn nearby_add(state: State<'_, Nearby>, invitation: String) -> Result<View> {
    let invite = Invite::parse(&invitation).map_err(error)?;
    {
        let mut guard = state.session.lock().map_err(error)?;
        let session = guard.as_mut().ok_or("Откройте хранилище")?;
        if invite.key == public_key(&session.data.secret)? {
            return Err("Это ваше приглашение".into());
        }
        let mut data = session.data.clone();
        if let Some(contact) = data.contacts.iter_mut().find(|c| c.invite.key == invite.key) {
            contact.invite = invite;
        } else {
            data.contacts.push(Contact { invite, messages: Vec::new() });
        }
        save(&state.file, session, &data)?;
        session.data = data;
    }
    state.view()
}

// Call invitations expire in memory. Never put them into the offline delivery queue.
#[tauri::command]
pub async fn nearby_signal(state: State<'_, Nearby>, key: String, text: String) -> Result<()> {
    if !text.starts_with(moon::mobile::CALL) { return Err("Неверный вызов".into()); }
    let packet = Packet::new(text).map_err(error)?;
    let (secret, peer) = {
        let guard = state.session.lock().map_err(error)?;
        let session = guard.as_ref().filter(|s| s.address.is_some()).ok_or("Подключись к Wi-Fi")?;
        let contact = session.data.contacts.iter().find(|c| c.invite.key == key).ok_or("Нет контакта")?;
        (Zeroizing::new(session.data.secret.clone()), contact.invite.clone())
    };
    tauri::async_runtime::spawn_blocking(move || nearby::send(&secret, &peer, &packet)
        .map_err(|_| "Собеседник недоступен. Откройте «Рядом» на обоих телефонах.".to_string()))
        .await.map_err(error)?
}

#[tauri::command]
pub fn nearby_signals(state: State<'_, Nearby>) -> Result<Vec<(String, String)>> {
    let mut state = state.session.lock().map_err(error)?;
    Ok(state.as_mut().map(|s| std::mem::take(&mut s.signals)).unwrap_or_default())
}

#[tauri::command]
pub fn nearby_queue(state: State<'_, Nearby>, key: String, text: String) -> Result<View> {
    {
        let mut guard = state.session.lock().map_err(error)?;
        let session = guard.as_mut().ok_or("Откройте хранилище")?;
        let mut data = session.data.clone();
        let contact = data.contacts.iter_mut().find(|c| c.invite.key == key).ok_or("Контакт не добавлен")?;
        contact.messages.push(Entry { packet: Packet::new(text).map_err(error)?, mine: true, delivered: false });
        save(&state.file, session, &data)?;
        session.data = data;
    }
    state.view()
}

#[tauri::command]
pub fn nearby_sms_prepare(state: State<'_, Nearby>, key: String, text: String) -> Result<String> {
    let guard = state.session.lock().map_err(error)?;
    let session = guard.as_ref().ok_or("Откройте хранилище")?;
    let contact = session.data.contacts.iter().find(|c| c.invite.key == key).ok_or("Контакт не добавлен")?;
    moon::sms::encrypt(&session.data.secret, &contact.invite.key, &text).map_err(error)
}

#[tauri::command]
pub fn nearby_sms_import(state: State<'_, Nearby>, key: String, code: String) -> Result<View> {
    {
        let mut guard = state.session.lock().map_err(error)?;
        let session = guard.as_mut().ok_or("Откройте хранилище")?;
        let mut data = session.data.clone();
        let contact = data.contacts.iter_mut().find(|c| c.invite.key == key).ok_or("Контакт не добавлен")?;
        let (id, text) = moon::sms::decrypt(&session.data.secret, &contact.invite.key, &code)?;
        if !contact.messages.iter().any(|entry| !entry.mine && entry.packet.id == id) {
            contact.messages.push(Entry { packet: Packet { id, text }, mine: false, delivered: true });
            save(&state.file, session, &data)?;
            session.data = data;
        }
    }
    state.view()
}

fn flush(nearby: Nearby) -> Result<()> {
    let (id, secret, pending) = {
        let mut guard = nearby.session.lock().map_err(error)?;
        let Some(session) = guard.as_mut() else { return Ok(()) };
        if session.sending || session.address.is_none() { return Ok(()) }
        let pending = session.data.contacts.iter().filter_map(|contact| {
            contact.messages.iter().find(|e| e.mine && !e.delivered)
                .map(|e| (contact.invite.clone(), e.packet.clone()))
        }).collect::<Vec<_>>();
        session.sending = true;
        (session.id.clone(), Zeroizing::new(session.data.secret.clone()), pending)
    };
    let result = (|| -> Result<()> {
        for (invite, packet) in pending {
            if !nearby.session.lock().map_err(error)?.as_ref().is_some_and(|s| s.id == id) {
                break;
            }
            if nearby::send(secret.as_str(), &invite, &packet).is_err() {
                continue;
            }
            let mut guard = nearby.session.lock().map_err(error)?;
            let Some(session) = guard.as_mut().filter(|s| s.id == id) else { break };
            let mut data = session.data.clone();
            if let Some(entry) = data.contacts.iter_mut().find(|c| c.invite.key == invite.key)
                .and_then(|c| c.messages.iter_mut().find(|e| e.mine && e.packet.id == packet.id)) {
                entry.delivered = true;
                save(&nearby.file, session, &data)?;
                session.data = data;
            }
        }
        Ok(())
    })();
    if let Some(session) = nearby.session.lock().map_err(error)?.as_mut().filter(|s| s.id == id) {
        session.sending = false;
    }
    result
}

#[tauri::command]
pub async fn nearby_flush(state: State<'_, Nearby>) -> Result<()> {
    let nearby = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || flush(nearby)).await.map_err(error)?
}
