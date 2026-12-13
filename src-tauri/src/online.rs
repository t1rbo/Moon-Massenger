// SPDX-License-Identifier: MPL-2.0
use moon::{
    mobile::username,
    online::{self, Account, Envelope, Registration},
};
use reqwest::{Response, StatusCode, Url};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, io, path::PathBuf, sync::Mutex, time::Duration};
use tauri::State;
use tempfile::NamedTempFile;

use crate::{error, Result};

#[derive(Clone, Serialize, Deserialize)]
struct Identity {
    server: String,
    username: String,
    secret: String,
    token: String,
    registered: bool,
    peers: HashMap<String, String>,
}

pub struct Client {
    file: PathBuf,
    identity: Mutex<Option<Identity>>,
    http: reqwest::Client,
    changes: tauri::async_runtime::Mutex<()>,
}

#[derive(Serialize)]
pub struct Peer {
    username: String,
    fingerprint: String,
    verified: bool,
}

#[derive(Serialize)]
pub struct SelfProfile {
    server: String,
    username: String,
    fingerprint: String,
    registered: bool,
}

#[derive(Serialize)]
pub struct Text {
    mine: bool,
    text: String,
}

impl Identity {
    fn profile(&self) -> Result<SelfProfile> {
        Ok(SelfProfile {
            server: self.server.clone(),
            username: self.username.clone(),
            fingerprint: online::fingerprint(&online::public_key(&self.secret)?)?,
            registered: self.registered,
        })
    }
}

impl Client {
    pub fn open(root: PathBuf) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let file = root.join("online-identity.json");
        let identity = match fs::read(&file) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err.into()),
        };
        Ok(Self {
            file,
            identity: Mutex::new(identity),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            changes: tauri::async_runtime::Mutex::new(()),
        })
    }

    fn saved(&self) -> Result<Option<Identity>> {
        Ok(self.identity.lock().map_err(error)?.clone())
    }

    fn active(&self) -> Result<Identity> {
        self.saved()?.filter(|identity| identity.registered)
            .ok_or_else(|| "Сначала зарегистрируйте онлайн-юзернейм.".into())
    }

    fn save(&self, identity: Identity) -> Result<()> {
        let mut state = self.identity.lock().map_err(error)?;
        let mut file = NamedTempFile::new_in(self.file.parent().ok_or("Папка аккаунта недоступна")?)
            .map_err(error)?;
        serde_json::to_writer(file.as_file_mut(), &identity).map_err(error)?;
        file.as_file().sync_all().map_err(error)?;
        file.persist(&self.file).map_err(error)?;
        *state = Some(identity);
        Ok(())
    }

    fn request(&self, identity: &Identity, method: reqwest::Method, route: &str) -> reqwest::RequestBuilder {
        self.http.request(method, format!("{}{}", identity.server, route))
            .bearer_auth(format!("{}.{}", identity.username, identity.token))
    }

    async fn lookup(&self, identity: &Identity, name: &str) -> Result<Account> {
        let user: Account = response(self.request(identity, reqwest::Method::GET, &format!("/v1/users/{name}"))).await?
            .json().await.map_err(error)?;
        if user.username != name {
            return Err("Сервер вернул другой юзернейм.".into());
        }
        Ok(user)
    }
}

fn server_url(value: &str) -> Result<String> {
    let url = Url::parse(value.trim()).map_err(|_| "Введите адрес сервера, например https://moon.example.com.")?;
    let loopback = cfg!(debug_assertions) && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if url.host_str().is_none() || (url.scheme() != "https" && !(loopback && url.scheme() == "http"))
        || !url.username().is_empty() || url.password().is_some()
        || url.path() != "/" || url.query().is_some() || url.fragment().is_some()
    {
        return Err("Укажите HTTPS-адрес сервера без пути и параметров.".into());
    }
    Ok(url.as_str().trim_end_matches('/').into())
}

async fn response(request: reqwest::RequestBuilder) -> Result<Response> {
    let reply = request.send().await.map_err(|_| "Сервер Moon недоступен.")?;
    match reply.status() {
        code if code.is_success() => Ok(reply),
        StatusCode::NOT_FOUND => Err("Пользователь не найден.".into()),
        StatusCode::CONFLICT => Err("Этот юзернейм уже занят.".into()),
        StatusCode::UNAUTHORIZED => Err("Сервер не принял данные аккаунта.".into()),
        code => Err(format!("Сервер Moon вернул ошибку {code}.")),
    }
}

#[tauri::command]
pub fn account(client: State<'_, Client>) -> Result<Option<SelfProfile>> {
    client.saved()?.map(|identity| identity.profile()).transpose()
}

#[tauri::command]
pub async fn register(client: State<'_, Client>, server: String, name: String) -> Result<SelfProfile> {
    let _guard = client.changes.lock().await;
    let name = username(&name)?;
    let server = server_url(&server)?;
    let mut identity = match client.saved()? {
        Some(state) if state.server == server && state.username == name => state,
        Some(state) if state.registered => return Err("На этом устройстве уже настроен аккаунт Moon.".into()),
        _ => {
            let state = Identity { server, username: name, secret: online::new_secret(), token: online::random_value::<32>(),
                registered: false, peers: HashMap::new() };
            client.save(state.clone())?;
            state
        }
    };
    response(client.http.post(format!("{}/v1/register", identity.server)).json(&Registration {
        account: Account { username: identity.username.clone(), public_key: online::public_key(&identity.secret)? },
        token: identity.token.clone(),
    })).await?;
    identity.registered = true;
    client.save(identity.clone())?;
    identity.profile()
}

#[tauri::command]
pub async fn find_user(client: State<'_, Client>, name: String) -> Result<Peer> {
    let identity = client.active()?;
    let name = username(&name)?;
    if name == identity.username {
        return Err("Введите юзернейм собеседника.".into());
    }
    let peer = client.lookup(&identity, &name).await?;
    let verified = match identity.peers.get(&name) {
        Some(key) if key == &peer.public_key => true,
        Some(_) => return Err("Ключ собеседника изменился. Чат заблокирован.".into()),
        None => false,
    };
    Ok(Peer { username: name, fingerprint: online::fingerprint(&peer.public_key)?, verified })
}

#[tauri::command]
pub async fn verify_user(client: State<'_, Client>, name: String, fingerprint: String) -> Result<()> {
    let _guard = client.changes.lock().await;
    let mut identity = client.active()?;
    let name = username(&name)?;
    if name == identity.username {
        return Err("Введите юзернейм собеседника.".into());
    }
    let peer = client.lookup(&identity, &name).await?;
    if identity.peers.get(&name).is_some_and(|key| key != &peer.public_key) {
        return Err("Ключ собеседника изменился. Чат заблокирован.".into());
    }
    let normalized = |value: &str| value.chars().filter(|ch| !ch.is_whitespace()).collect::<String>().to_ascii_uppercase();
    if normalized(&fingerprint) != normalized(&online::fingerprint(&peer.public_key)?) {
        return Err("Контрольный код не совпадает.".into());
    }
    identity.peers.insert(name, peer.public_key);
    client.save(identity)
}

#[tauri::command]
pub async fn send_text(client: State<'_, Client>, name: String, text: String) -> Result<()> {
    let identity = client.active()?;
    let name = username(&name)?;
    let peer = identity.peers.get(&name).ok_or("Сначала проверьте ключ собеседника.")?;
    let message = online::encrypt(&identity.secret, peer, &identity.username, &name, &text)?;
    response(client.request(&identity, reqwest::Method::POST, "/v1/messages").json(&message)).await?;
    Ok(())
}

#[tauri::command]
pub async fn read_thread(client: State<'_, Client>, name: String) -> Result<Vec<Text>> {
    let identity = client.active()?;
    let name = username(&name)?;
    let peer = identity.peers.get(&name).ok_or("Сначала проверьте ключ собеседника.")?;
    let messages: Vec<Envelope> = response(
        client.request(&identity, reqwest::Method::GET, &format!("/v1/threads/{name}"))
    ).await?.json().await.map_err(error)?;
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for message in messages {
        let mine = message.from == identity.username && message.to == name;
        let theirs = message.to == identity.username && message.from == name;
        if (mine || theirs) && seen.insert((message.from.clone(), message.id.clone())) {
            let text = online::decrypt(&identity.secret, peer, &message)
                .unwrap_or_else(|_| "Не удалось проверить подлинность сообщения.".into());
            result.push(Text { mine, text });
        }
    }
    Ok(result)
}
