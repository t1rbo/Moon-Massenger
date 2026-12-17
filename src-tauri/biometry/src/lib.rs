// SPDX-License-Identifier: MPL-2.0
use serde_json::Value;
use tauri::{
    plugin::{Builder, PluginHandle, TauriPlugin},
    Manager, Runtime,
};

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_moonkey);

struct MoonKey<R: Runtime>(PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("moonkey")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            let handle = api.register_android_plugin("app.moonchat.keys", "MoonKeyPlugin")?;
            #[cfg(target_os = "ios")]
            let handle = api.register_ios_plugin(init_plugin_moonkey)?;
            app.manage(MoonKey(handle));
            Ok(())
        })
        .build()
}

pub async fn call<R: Runtime>(
    app: &tauri::AppHandle<R>,
    command: &'static str,
    args: Value,
) -> Result<Value, String> {
    app.state::<MoonKey<R>>()
        .inner()
        .0
        .run_mobile_plugin_async(command, args)
        .await
        .map_err(|_| "Биометрия недоступна или отменена. Используй парольную фразу.".into())
}
