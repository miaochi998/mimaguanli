//! 桌面端 Rust 侧。
//!
//! 所有密钥与加解密都在这里，前端拿不到任何密钥。

mod client;
mod commands;

pub fn run() {
    tauri::Builder::default()
        .manage(commands::AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::app_prelogin,
            commands::app_login,
            commands::app_logout,
            commands::app_session,
            commands::app_search,
            commands::app_item_detail,
            commands::app_reveal,
            commands::app_create_space,
            commands::app_create_item,
            commands::app_parse_preview,
            commands::app_sync,
        ])
        .run(tauri::generate_context!())
        .expect("Tauri 启动失败");
}
