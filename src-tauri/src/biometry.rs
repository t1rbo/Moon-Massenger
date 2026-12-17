// SPDX-License-Identifier: MPL-2.0
use super::*;
use serde_json::{json, Value};
#[cfg(mobile)]
use tauri_plugin_moonkey::call;

#[tauri::command]
pub async fn biometric_status(app: tauri::AppHandle) -> Result<Value> {
    #[cfg(mobile)]
    return call(&app, "status", json!({})).await;
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(json!({"available": false, "enabled": false}))
    }
}

#[tauri::command]
pub async fn biometric_change(app: tauri::AppHandle, password: Option<String>) -> Result<()> {
    #[cfg(not(mobile))]
    {
        let _ = (app, password);
        Err("Только на телефоне".into())
    }
    #[cfg(mobile)]
    {
        let state = app.state::<Mutex<Store>>();
        let salt = lock(&state)?.protection.as_ref().unwrap().salt.clone();
        if let Some(password) = password {
            let password = Zeroizing::new(password);
            let key = tauri::async_runtime::spawn_blocking(move || {
                derive_key(&password, &salt).map_err(error)
            })
            .await
            .map_err(error)??;
            {
                let store = lock(&state)?;
                let Some(SavedProfile::Encrypted(vault)) = store.saved_profile()? else {
                    return Err("Профиль не найден".into());
                };
                unseal(&key, &vault).map_err(error)?;
            }
            call(
                &app,
                "enable",
                json!({"key": moon::online::encode(&key[..])}),
            )
            .await?;
        } else {
            call(&app, "disable", json!({})).await?;
        }
        Ok(())
    }
}

#[tauri::command]
pub async fn biometric_login(app: tauri::AppHandle) -> Result<()> {
    #[cfg(not(mobile))]
    {
        let _ = app;
        Err("Только на телефоне".into())
    }
    #[cfg(mobile)]
    {
        let mut response = call(&app, "unlock", json!({})).await?;
        let Value::String(encoded) = response["key"].take() else {
            return Err("Нет ключа профиля".into());
        };
        let encoded = Zeroizing::new(encoded);
        let key = Zeroizing::new(moon::online::decode_fixed::<32>(&encoded)?);
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Mutex<Store>>();
            let mut store = state.lock().map_err(error)?;
            if store.protection.is_some() {
                return Err("Профиль уже открыт".into());
            }
            let Some(SavedProfile::Encrypted(vault)) = store.saved_profile()? else {
                return Err("Профиль не найден".into());
            };
            store.open_vault(key, vault)
        })
        .await
        .map_err(error)?
    }
}
