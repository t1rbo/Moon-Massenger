// SPDX-License-Identifier: MPL-2.0
use moon::mobile::{username, validate_message, STICKERS};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};
use tauri::{Manager, State};
use tempfile::NamedTempFile;
use uuid::Uuid;

mod online;
mod nearby;

const CHUNK_BYTES: usize = 256 * 1024;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Serialize, Deserialize)]
struct Message {
    kind: String,
    text: String,
    mine: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    attachment: Option<Attachment>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Attachment {
    id: String,
    bytes: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Chat {
    username: String,
    title: String,
    messages: Vec<Message>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Profile {
    username: String,
    chats: Vec<Chat>,
}

struct Upload {
    file: NamedTempFile,
    name: String,
    kind: String,
    chat: String,
    written: u64,
}

struct Store {
    root: PathBuf,
    profile: Profile,
    uploads: HashMap<String, Upload>,
}

fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Store {
    fn open(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(root.join("attachments")).map_err(error)?;
        let profile = match fs::read(root.join("profile.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(error)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Profile {
                username: "moon_user".into(),
                chats: vec![Chat {
                    username: "moon_notes".into(),
                    title: "Избранное".into(),
                    messages: Vec::new(),
                }],
            },
            Err(err) => return Err(error(err)),
        };
        Ok(Self { root, profile, uploads: HashMap::new() })
    }

    fn commit(&mut self, profile: Profile) -> Result<()> {
        let mut file = NamedTempFile::new_in(&self.root).map_err(error)?;
        serde_json::to_writer(file.as_file_mut(), &profile).map_err(error)?;
        file.as_file().sync_all().map_err(error)?;
        file.persist(self.root.join("profile.json")).map_err(error)?;
        self.profile = profile;
        Ok(())
    }
}

fn lock<'a>(state: &'a State<'_, Mutex<Store>>) -> Result<MutexGuard<'a, Store>> {
    state.lock().map_err(|_| "Хранилище недоступно".into())
}

fn chat<'a>(profile: &'a mut Profile, name: &str) -> Result<&'a mut Chat> {
    profile.chats.iter_mut().find(|chat| chat.username == name)
        .ok_or_else(|| "Чат не найден".into())
}

#[tauri::command]
fn snapshot(state: State<'_, Mutex<Store>>) -> Result<(Profile, [&'static str; 6])> {
    Ok((lock(&state)?.profile.clone(), STICKERS))
}

#[tauri::command]
fn set_username(state: State<'_, Mutex<Store>>, value: String) -> Result<Profile> {
    let value = username(&value).map_err(error)?;
    let mut store = lock(&state)?;
    let mut profile = store.profile.clone();
    if profile.chats.iter().any(|item| item.username == value) {
        return Err("Этот юзернейм уже используется в локальном списке.".into());
    }
    profile.username = value;
    store.commit(profile.clone())?;
    Ok(profile)
}

#[tauri::command]
fn open_chat(state: State<'_, Mutex<Store>>, value: String) -> Result<Profile> {
    let value = username(&value).map_err(error)?;
    let mut store = lock(&state)?;
    let mut profile = store.profile.clone();
    if value == profile.username {
        return Err("Для записей себе откройте «Избранное».".into());
    }
    if profile.chats.iter().all(|chat| chat.username != value) {
        profile.chats.push(Chat { title: format!("@{value}"), username: value, messages: Vec::new() });
        store.commit(profile.clone())?;
    }
    Ok(profile)
}

#[tauri::command]
fn send(state: State<'_, Mutex<Store>>, target: String, kind: String, text: String) -> Result<Profile> {
    validate_message(&kind, &text).map_err(error)?;
    let mut store = lock(&state)?;
    let mut profile = store.profile.clone();
    chat(&mut profile, &target)?.messages.push(Message { kind, text, mine: true, attachment: None });
    store.commit(profile.clone())?;
    Ok(profile)
}

#[tauri::command]
fn begin_upload(state: State<'_, Mutex<Store>>, target: String, name: String, gif: bool) -> Result<String> {
    let mut store = lock(&state)?;
    if store.profile.chats.iter().all(|chat| chat.username != target) {
        return Err("Чат не найден".into());
    }
    if name.is_empty() || name.len() > 1024 || name.chars().any(char::is_control) {
        return Err("Недопустимое имя файла".into());
    }
    let id = Uuid::new_v4().to_string();
    let file = NamedTempFile::new_in(&store.root).map_err(error)?;
    let kind = if gif { "gif" } else { "file" }.to_owned();
    store.uploads.insert(id.clone(), Upload { file, name, kind, chat: target, written: 0 });
    Ok(id)
}

#[tauri::command]
fn upload_chunk(state: State<'_, Mutex<Store>>, id: String, offset: u64, bytes: Vec<u8>) -> Result<()> {
    let mut store = lock(&state)?;
    let upload = store.uploads.get_mut(&id).ok_or("Загрузка не найдена")?;
    if offset != upload.written || bytes.is_empty() || bytes.len() > CHUNK_BYTES {
        return Err("Некорректный фрагмент файла".into());
    }
    if let Err(err) = upload.file.write_all(&bytes) {
        store.uploads.remove(&id);
        return Err(error(err));
    }
    upload.written += bytes.len() as u64;
    Ok(())
}

#[tauri::command]
fn cancel_upload(state: State<'_, Mutex<Store>>, id: String) -> Result<()> {
    lock(&state)?.uploads.remove(&id);
    Ok(())
}

#[tauri::command]
fn finish_upload(state: State<'_, Mutex<Store>>, id: String, size: u64) -> Result<Profile> {
    let mut store = lock(&state)?;
    let mut upload = store.uploads.remove(&id).ok_or("Загрузка не найдена")?;
    if size != upload.written {
        return Err("Файл загружен не полностью".into());
    }
    if upload.kind == "gif" {
        let mut signature = [0; 6];
        upload.file.seek(SeekFrom::Start(0)).map_err(error)?;
        if upload.file.read_exact(&mut signature).is_err() || !matches!(&signature, b"GIF87a" | b"GIF89a") {
            return Err("Выберите действительный GIF-файл.".into());
        }
    }
    let stored_name = if upload.kind == "gif" { format!("{id}.gif") } else { format!("{id}.bin") };
    let path = store.root.join("attachments").join(&stored_name);
    let mut profile = store.profile.clone();
    chat(&mut profile, &upload.chat)?.messages.push(Message {
        kind: upload.kind,
        text: upload.name,
        mine: true,
        attachment: Some(Attachment { id: stored_name, bytes: size }),
    });
    upload.file.as_file().sync_all().map_err(error)?;
    upload.file.persist_noclobber(&path).map_err(error)?;
    if let Err(err) = store.commit(profile.clone()) {
        let _ = fs::remove_file(path);
        return Err(err);
    }
    Ok(profile)
}

#[tauri::command]
fn gif_path(state: State<'_, Mutex<Store>>, id: String) -> Result<String> {
    let store = lock(&state)?;
    let known = store.profile.chats.iter().flat_map(|chat| &chat.messages)
        .any(|message| message.kind == "gif" && message.attachment.as_ref().is_some_and(|file| file.id == id));
    if !known {
        return Err("Вложение не найдено".into());
    }
    Ok(store.root.join("attachments").join(id).to_string_lossy().into_owned())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let root = app.path().app_data_dir()?;
            let store = Store::open(root.clone()).map_err(std::io::Error::other)?;
            app.manage(Mutex::new(store));
            app.manage(online::Client::open(root.clone())?);
            app.manage(nearby::Nearby::new(root));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            snapshot, set_username, open_chat, send, begin_upload, upload_chunk,
            cancel_upload, finish_upload, gif_path,
            online::account, online::register, online::find_user, online::verify_user,
            online::send_text, online::read_thread,
            nearby::nearby_status, nearby::nearby_unlock, nearby::nearby_lock,
            nearby::nearby_add, nearby::nearby_queue, nearby::nearby_flush,
            nearby::nearby_sms_prepare, nearby::nearby_sms_import
        ])
        .run(tauri::generate_context!())
        .expect("Moon failed to start");
}
