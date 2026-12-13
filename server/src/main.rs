// SPDX-License-Identifier: MPL-2.0
use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use moon::{
    mobile::username,
    online::{decode, decode_fixed, Account, Envelope, Registration, MAX_CIPHERTEXT_BYTES},
};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, MutexGuard};
use subtle::ConstantTimeEq;

type Db = Arc<Mutex<Connection>>;
type Api<T> = Result<T, StatusCode>;

fn lock(db: &Db) -> Api<MutexGuard<'_, Connection>> {
    db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

fn database_error(_: rusqlite::Error) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

fn canonical(value: &str) -> Api<String> {
    username(value).map_err(|_| StatusCode::BAD_REQUEST)
}

fn token_hash(token: &str) -> Api<[u8; 32]> {
    Ok(Sha256::digest(decode_fixed::<32>(token).map_err(|_| StatusCode::UNAUTHORIZED)?).into())
}

fn authenticate(db: &Connection, headers: &HeaderMap) -> Api<String> {
    let token = headers.get(AUTHORIZATION).and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Bearer ")).ok_or(StatusCode::UNAUTHORIZED)?;
    let (name, token) = token.split_once('.').ok_or(StatusCode::UNAUTHORIZED)?;
    let hash = token_hash(token)?;
    let stored: Option<Vec<u8>> = db.query_row(
        "SELECT token_hash FROM accounts WHERE username=?1", [name], |row| row.get(0)
    ).optional().map_err(database_error)?;
    if !stored.is_some_and(|stored| bool::from(stored.as_slice().ct_eq(&hash))) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(name.to_owned())
}

async fn register(State(db): State<Db>, Json(data): Json<Registration>) -> Api<StatusCode> {
    let name = canonical(&data.account.username)?;
    decode_fixed::<32>(&data.account.public_key).map_err(|_| StatusCode::BAD_REQUEST)?;
    let hash = token_hash(&data.token)?;
    let db = lock(&db)?;
    let inserted = db.execute(
        "INSERT INTO accounts VALUES (?1,?2,?3) ON CONFLICT(username) DO NOTHING",
        params![name, data.account.public_key, hash.as_slice()],
    ).map_err(database_error)?;
    if inserted == 0 {
        let stored: (String, Vec<u8>) = db.query_row(
            "SELECT public_key, token_hash FROM accounts WHERE username=?1", [&name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).map_err(database_error)?;
        if stored.0 != data.account.public_key || !bool::from(stored.1.as_slice().ct_eq(&hash)) {
            return Err(StatusCode::CONFLICT);
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn lookup(State(db): State<Db>, headers: HeaderMap, Path(name): Path<String>) -> Api<Json<Account>> {
    let db = lock(&db)?;
    authenticate(&db, &headers)?;
    let username = canonical(&name)?;
    let public_key = db.query_row("SELECT public_key FROM accounts WHERE username=?1", [&username], |row| row.get(0))
        .optional().map_err(database_error)?.ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(Account { username, public_key }))
}

async fn send(State(db): State<Db>, headers: HeaderMap, Json(message): Json<Envelope>) -> Api<StatusCode> {
    let db = lock(&db)?;
    let from = authenticate(&db, &headers)?;
    let size = decode(&message.ciphertext).map_err(|_| StatusCode::BAD_REQUEST)?.len();
    if message.from != from || message.to == from || canonical(&message.to)? != message.to
        || decode_fixed::<16>(&message.id).is_err()
        || decode_fixed::<24>(&message.nonce).is_err()
        || !(16..=MAX_CIPHERTEXT_BYTES).contains(&size)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE username=?1)", [&message.to], |row| row.get(0)).map_err(database_error)?;
    if !exists {
        return Err(StatusCode::NOT_FOUND);
    }
    db.execute(
        "INSERT INTO messages VALUES (?1,?2,?3,?4,?5) ON CONFLICT(sender,id) DO NOTHING",
        params![message.from, message.to, message.id, message.nonce, message.ciphertext],
    ).map_err(database_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn thread(State(db): State<Db>, headers: HeaderMap, Path(peer): Path<String>) -> Api<Json<Vec<Envelope>>> {
    let peer = canonical(&peer)?;
    let db = lock(&db)?;
    let me = authenticate(&db, &headers)?;
    let mut query = db.prepare(
        "SELECT id,sender,recipient,nonce,ciphertext FROM messages
         WHERE (sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1)
         ORDER BY rowid DESC LIMIT 100",
    ).map_err(database_error)?;
    let mut messages = query.query_map(params![me, peer], |row| Ok(Envelope {
        id: row.get(0)?, from: row.get(1)?, to: row.get(2)?, nonce: row.get(3)?, ciphertext: row.get(4)?,
    })).map_err(database_error)?.collect::<Result<Vec<_>, _>>().map_err(database_error)?;
    messages.reverse();
    Ok(Json(messages))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var("MOON_DATABASE").unwrap_or_else(|_| "moon-server.sqlite3".into());
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS accounts (
           username TEXT PRIMARY KEY, public_key TEXT NOT NULL, token_hash BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS messages (
           sender TEXT NOT NULL REFERENCES accounts(username),
           recipient TEXT NOT NULL REFERENCES accounts(username),
           id TEXT NOT NULL, nonce TEXT NOT NULL, ciphertext TEXT NOT NULL,
           PRIMARY KEY(sender,id)
         );
         CREATE INDEX IF NOT EXISTS messages_by_pair ON messages(sender,recipient);",
    )?;
    let app = Router::new()
        .route("/health", get(|| async { "Moon" }))
        .route("/v1/register", post(register))
        .route("/v1/users/{name}", get(lookup))
        .route("/v1/messages", post(send))
        .route("/v1/threads/{peer}", get(thread))
        .layer(DefaultBodyLimit::max(40 * 1024))
        .with_state(Arc::new(Mutex::new(db)));
    let bind = std::env::var("MOON_BIND").unwrap_or_else(|_| "127.0.0.1:8787".into());
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    println!("Moon listening on {bind}");
    axum::serve(listener, app).await?;
    Ok(())
}
