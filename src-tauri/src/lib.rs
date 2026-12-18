// SPDX-License-Identifier: MPL-2.0
use moon::attachments;
use moon::mobile::{username, validate_message, STICKERS};
use moon::nearby::{derive_key, seal, unseal, VaultFile, VaultKey};
use moon::online::random_value;
use zeroize::Zeroizing;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};
use tauri::{Manager, State};
use tempfile::NamedTempFile;
use uuid::Uuid;

mod biometry;
mod online;
mod nearby;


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
    signature: Vec<u8>,
}

struct Store {
    root: PathBuf,
    profile: Profile,
    protection: Option<Protection>,
    uploads: HashMap<String, Upload>,
}

struct Protection {
    key: VaultKey,
    salt: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedProfile {
    Encrypted(VaultFile),
    Legacy(Profile),
}

fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Store {
    fn open(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(root.join("attachments")).map_err(error)?;
        Ok(Self {
            root,
            profile: Profile { username: String::new(), chats: Vec::new() },
            protection: None,
            uploads: HashMap::new(),
        })
    }

    fn saved_profile(&self) -> Result<Option<SavedProfile>> {
        match fs::read(self.root.join("profile.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(error),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => return Err(error(err)),
        }
    }

    fn unlock(&mut self, name: &str, password: &str, mode: &str) -> Result<()> {
        if self.protection.is_some() {
            return Err("Профиль уже открыт.".into());
        }
        if password.is_empty() || password.len() > 1024 {
            return Err("Введите парольную фразу до 1024 байт.".into());
        }
        let saved = self.saved_profile()?;
        let profile = match (mode, saved) {
            ("login", Some(SavedProfile::Encrypted(vault))) => {
                let key = derive_key(password, &vault.salt).map_err(error)?;
                return self.open_vault(key, vault);
            }
            ("migrate", Some(SavedProfile::Legacy(profile))) => profile,
            ("create", None) => {
                let name = username(name)?;
                if name == "moon_notes" {
                    return Err("Это имя используется для «Избранного».".into());
                }
                Profile {
                    username: name,
                    chats: vec![Chat {
                        username: "moon_notes".into(),
                        title: "Избранное".into(),
                        messages: Vec::new(),
                    }],
                }
            }
            _ => return Err("Состояние профиля изменилось. Откройте Moon заново.".into()),
        };
        if password.trim().chars().count() < 12 {
            return Err("Используйте не менее 12 символов.".into());
        }
        let salt = random_value::<16>();
        let key = derive_key(password, &salt).map_err(error)?;
        let protection = Protection { key, salt };
        self.persist(&profile, &protection, mode == "create")?;
        self.activate(profile, protection)
    }

    fn open_vault(&mut self, key: VaultKey, vault: VaultFile) -> Result<()> {
        let bytes = unseal(&key, &vault).map_err(error)?;
        self.activate(serde_json::from_slice(&bytes).map_err(error)?, Protection { key, salt: vault.salt })
    }

    fn activate(&mut self, profile: Profile, protection: Protection) -> Result<()> {
        let dir = self.root.join("attachments");
        for file in profile.chats.iter().flat_map(|c| &c.messages).filter_map(|m| m.attachment.as_ref()) {
            let (stem, ext) = file.id.rsplit_once('.').ok_or("Некорректное вложение")?;
            if !matches!(ext, "bin" | "gif") || Uuid::parse_str(stem).is_err() {
                return Err("Некорректное имя вложения".into());
            }
            let plain = dir.join(&file.id);
            if !plain.try_exists().map_err(error)? { continue; }
            let path = dir.join(format!("{}.moon", file.id));
            // A crash after persist leaves both copies. Verify before removing the original.
            if !path.try_exists().map_err(error)? {
                let mut temp = NamedTempFile::new_in(&dir).map_err(error)?;
                attachments::encrypt(&mut fs::File::open(&plain).map_err(error)?, &mut temp,
                    &protection.key, &file.id, file.bytes).map_err(error)?;
                temp.as_file().sync_all().map_err(error)?;
                temp.persist_noclobber(&path).map_err(error)?;
            }
            attachments::decrypt(&mut fs::File::open(path).map_err(error)?, &mut io::sink(),
                &protection.key, &file.id, file.bytes).map_err(error)?;
            fs::remove_file(plain).map_err(error)?;
        }
        self.profile = profile;
        self.protection = Some(protection);
        Ok(())
    }

    fn persist(&self, profile: &Profile, protection: &Protection, create: bool) -> Result<()> {
        let bytes = Zeroizing::new(serde_json::to_vec(profile).map_err(error)?);
        let encrypted = seal(&protection.key, &protection.salt, &bytes).map_err(error)?;
        let mut file = NamedTempFile::new_in(&self.root).map_err(error)?;
        serde_json::to_writer(file.as_file_mut(), &encrypted).map_err(error)?;
        file.as_file().sync_all().map_err(error)?;
        let path = self.root.join("profile.json");
        if create {
            file.persist_noclobber(path).map_err(error)?;
        } else {
            file.persist(path).map_err(error)?;
        }
        Ok(())
    }

    fn commit(&mut self, profile: Profile) -> Result<()> {
        let protection = self.protection.as_ref().ok_or("Профиль закрыт.")?;
        self.persist(&profile, protection, false)?;
        self.profile = profile;
        Ok(())
    }
}

fn lock<'a>(state: &'a State<'_, Mutex<Store>>) -> Result<MutexGuard<'a, Store>> {
    let store = state.lock().map_err(|_| "Хранилище недоступно")?;
    if store.protection.is_none() {
        return Err("Сначала откройте локальный профиль.".into());
    }
    Ok(store)
}

#[tauri::command]
fn lock_profile(state: State<'_, Mutex<Store>>) -> Result<()> {
    let mut store = state.lock().map_err(error)?;
    store.protection = None;
    store.profile.username.clear();
    store.profile.chats.clear();
    store.uploads.clear();
    Ok(())
}

#[tauri::command]
fn profile_mode(state: State<'_, Mutex<Store>>) -> Result<&'static str> {
    let store = state.lock().map_err(error)?;
    if store.protection.is_some() {
        return Ok("open");
    }
    Ok(match store.saved_profile()? {
        None => "create",
        Some(SavedProfile::Legacy(_)) => "migrate",
        Some(SavedProfile::Encrypted(_)) => "login",
    })
}

#[tauri::command]
async fn unlock_profile(app: tauri::AppHandle, name: String, password: String, mode: String) -> Result<()> {
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Mutex<Store>>();
        let mut store = state.lock().map_err(error)?;
        store.unlock(&name, &password, &mode)
    }).await.map_err(error)?
}

fn chat<'a>(profile: &'a mut Profile, name: &str) -> Result<&'a mut Chat> {
    profile.chats.iter_mut().find(|chat| chat.username == name)
        .ok_or_else(|| "Чат не найден".into())
}

#[tauri::command]
fn snapshot(state: State<'_, Mutex<Store>>) -> Result<(Profile, [&'static str; STICKERS.len()])> {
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
    store.uploads.insert(id.clone(), Upload { file, name, kind, chat: target, written: 0, signature: Vec::new() });
    Ok(id)
}

#[tauri::command]
fn upload_chunk(state: State<'_, Mutex<Store>>, id: String, offset: u64, bytes: Vec<u8>) -> Result<()> {
    let mut store = lock(&state)?;
    let Store { protection, uploads, .. } = &mut *store;
    let upload = uploads.get_mut(&id).ok_or("Загрузка не найдена")?;
    if offset != upload.written || bytes.is_empty() || bytes.len() > attachments::CHUNK || offset % attachments::CHUNK as u64 != 0 {
        return Err("Некорректный фрагмент файла".into());
    }
    if offset == 0 { upload.signature.extend(bytes.iter().take(6)); }
    let name = format!("{}.{}", id, if upload.kind == "gif" { "gif" } else { "bin" });
    if let Err(err) = attachments::write_chunk(&mut upload.file, &protection.as_ref().unwrap().key, &name, offset, &bytes) {
        uploads.remove(&id);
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
    if upload.kind == "gif" && !matches!(upload.signature.as_slice(), b"GIF87a" | b"GIF89a") {
        return Err("Выберите действительный GIF-файл.".into());
    }
    let stored_name = if upload.kind == "gif" { format!("{id}.gif") } else { format!("{id}.bin") };
    if size == 0 {
        attachments::write_chunk(&mut upload.file, &store.protection.as_ref().unwrap().key, &stored_name, 0, &[]).map_err(error)?;
    }
    let path = store.root.join("attachments").join(format!("{stored_name}.moon"));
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
fn gif_data(state: State<'_, Mutex<Store>>, id: String) -> Result<tauri::ipc::Response> {
    let store = lock(&state)?;
    let file = store.profile.chats.iter().flat_map(|chat| &chat.messages)
        .filter(|m| m.kind == "gif").filter_map(|m| m.attachment.as_ref())
        .find(|file| file.id == id).ok_or("Вложение не найдено")?;
    if file.bytes > 24 * 1024 * 1024 { return Err("GIF слишком большой для предпросмотра".into()); }
    let path = store.root.join("attachments").join(format!("{id}.moon"));
    let mut bytes = Vec::new();
    attachments::decrypt(&mut fs::File::open(path).map_err(error)?, &mut bytes,
        &store.protection.as_ref().unwrap().key, &id, file.bytes).map_err(error)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_moonkey::init());
    builder
        .setup(|app| {
            let root = app.path().app_data_dir()?;
            let store = Store::open(root.clone()).map_err(std::io::Error::other)?;
            app.manage(Mutex::new(store));
            app.manage(online::Client::open(root.clone())?);
            app.manage(nearby::Nearby::new(root));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            biometry::biometric_status, biometry::biometric_change, biometry::biometric_login,
            profile_mode, unlock_profile, lock_profile, snapshot, set_username, open_chat, send, begin_upload, upload_chunk,
            cancel_upload, finish_upload, gif_data,
            online::account, online::register, online::find_user, online::verify_user,
            online::send_text, online::read_thread,
            nearby::nearby_signal, nearby::nearby_signals, nearby::nearby_status, nearby::nearby_unlock, nearby::nearby_lock,
            nearby::nearby_add, nearby::nearby_queue, nearby::nearby_flush,
            nearby::nearby_sms_prepare, nearby::nearby_sms_import
        ])
        .run(tauri::generate_context!())
        .expect("Moon failed to start");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_profile_survives_restart_and_rejects_overwrite() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().to_path_buf();
        let mut store = Store::open(root.clone()).unwrap();
        let password = "local test passphrase";
        store.unlock("@Moon_Test", password, "create").unwrap();
        let mut changed = store.profile.clone();
        changed.chats[0].messages.push(Message {
            kind: "text".into(),
            text: "private message".into(),
            mine: true,
            attachment: None,
        });
        store.commit(changed).unwrap();
        drop(store);
        let file = root.join("profile.json");
        let saved = fs::read_to_string(&file).unwrap();
        for value in [password, "moon_test", "private message"] {
            assert!(!saved.contains(value));
        }
        let mut reopened = Store::open(root).unwrap();
        assert!(reopened.unlock("other", password, "create").is_err());
        assert!(reopened.unlock("", "wrong password", "login").is_err());
        assert!(reopened.protection.is_none());
        assert_eq!(fs::read_to_string(&file).unwrap(), saved);
        reopened.unlock("", password, "login").unwrap();
        assert_eq!(reopened.profile.username, "moon_test");
        assert_eq!(reopened.profile.chats[0].messages[0].text, "private message");
    }

    #[test]
    fn legacy_file_and_device_key() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let mut store = Store::open(root.to_owned()).unwrap();
        let id = format!("{}.gif", Uuid::new_v4());
        let path = root.join("attachments").join(&id);
        let data = b"GIF89a-local-private";
        fs::write(&path, data).unwrap();
        let legacy = serde_json::json!({"username":"alice", "chats":[{
            "username":"friend","title":"Friend","messages":[{
                "kind":"gif","text":"test.gif","mine":true,"attachment":{"id":id,"bytes":data.len()}
            }]
        }]});
        fs::write(root.join("profile.json"), legacy.to_string()).unwrap();
        store.unlock("", "legacy test passphrase", "migrate").unwrap();
        assert!(!path.exists());
        let key = store.protection.as_ref().unwrap().key.clone();
        let saved = fs::read(root.join("attachments").join(format!("{id}.moon"))).unwrap();
        assert!(!saved.windows(data.len()).any(|w| w == data));
        drop(store);
        let mut next = Store::open(root.to_owned()).unwrap();
        let vault = || serde_json::from_slice(&fs::read(root.join("profile.json")).unwrap()).unwrap();
        assert!(next.open_vault(Zeroizing::new([0;32]), vault()).is_err());
        assert!(next.protection.is_none());
        next.open_vault(key.clone(), vault()).unwrap();
        let mut decoded = vec![];
        attachments::decrypt(&mut &saved[..], &mut decoded, &key, &id, data.len() as u64).unwrap();
        assert_eq!(decoded, data);
    }

    #[test]
    fn migration_preserves_existing_chats() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("profile.json");
        let original = r#"{"username":"prior_user","chats":[{"username":"friend","title":"Друг","messages":[]}]}"#;
        fs::write(&file, original).unwrap();
        let mut store = Store::open(folder.path().to_path_buf()).unwrap();
        assert!(store.unlock("", "short", "migrate").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        store.unlock("", "legacy test passphrase", "migrate").unwrap();
        assert!(matches!(store.saved_profile().unwrap(), Some(SavedProfile::Encrypted(_))));
        assert_eq!(store.profile.username, "prior_user");
        assert_eq!(store.profile.chats[0].title, "Друг");
    }
}
