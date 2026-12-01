//! 集成测试公共辅助。
//!
//! 用 tower 的 oneshot 直接打路由，不监听端口。

#![allow(dead_code)]

use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use http_body_util::BodyExt;
use pm_server::{build_router, db::Db, AppState, Config};
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub struct TestApp {
    pub router: Router,
    pub db: Db,
    dir: std::path::PathBuf,
}

impl TestApp {
    pub fn db(&self) -> Db {
        self.db.clone()
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn new_app() -> TestApp {
    let dir = std::env::temp_dir().join(format!("pm-it-{}", uuid::Uuid::new_v4()));
    let cfg = Config {
        data_dir: dir.to_string_lossy().to_string(),
        listen_addr: "127.0.0.1:0".into(),
        log_level: "error".into(),
        log_format: "text".into(),
        web_dir: None,
        session_ttl_hours: 12,
        allowed_hosts: vec![],
    };
    let db = Db::open(&cfg).expect("打开测试库失败");
    let router = build_router(AppState::new(db.clone(), cfg));
    TestApp { router, db, dir }
}

pub async fn send(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(req).await.expect("请求失败");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("读 body 失败")
        .to_bytes();
    let value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }))
    };
    (status, value)
}

pub fn post_json(uri: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap()
}

pub fn put_json(uri: &str, body: &Value, token: &str) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap()
}

pub fn patch_json(uri: &str, body: &Value, token: &str) -> Request<Body> {
    Request::builder()
        .method("PATCH")
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap()
}

pub fn post_auth(uri: &str, body: &Value, token: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap()
}

pub fn post_login(body: &Value) -> Request<Body> {
    let mut req = post_json("/api/v1/auth/login", body);
    // login 需要 ConnectInfo（用于 IP 限速），测试里人工注入
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 12345))));
    req
}

pub fn get_with_token(uri: &str, token: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method("GET").uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    builder.body(Body::empty()).unwrap()
}

pub fn delete_with_token(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method("DELETE")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

pub const PASSWORD_BYTES: [u8; 32] = [0x22; 32];
pub const MEMBER_PASSWORD: [u8; 32] = [0x77; 32];

pub fn register_body() -> Value {
    json!({
        "employee_no": "001",
        "email": "Zhang@Bonnei.com",
        "display_name": "张三",
        "kdf_salt": b64(&[0x11u8; 16]),
        "kdf_params": {"m": 65536, "t": 3, "p": 1},
        "auth_key": b64(&PASSWORD_BYTES),
        "public_key": b64(&[0x33u8; 32]),
        "enc_private_key": b64(&[0x44u8; 73]),
        "enc_master_for_recovery": b64(&[0x55u8; 73]),
        "recovery_proof": b64(&[0x66u8; 32]),
    })
}

pub fn login_body_for(email: &str, key: &[u8; 32], device_type: &str) -> Value {
    json!({
        "email": email,
        "auth_key": b64(key),
        "device": {"name": "测试机", "os": "macos", "device_type": device_type}
    })
}

pub fn login_body() -> Value {
    login_body_for("zhang@bonnei.com", &PASSWORD_BYTES, "desktop")
}

/// 注册首个管理员，返回 (app, 注册响应)。
pub async fn setup() -> (TestApp, Value) {
    let app = new_app();
    let (status, body) = send(
        &app.router,
        post_json("/api/v1/auth/register", &register_body()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "注册应成功，实际：{body}");
    (app, body)
}

/// 注册并登录，返回 token。
pub async fn setup_logged_in() -> (TestApp, String) {
    let (app, _) = setup().await;
    let (status, body) = send(&app.router, post_login(&login_body())).await;
    assert_eq!(status, StatusCode::OK, "登录应成功：{body}");
    let token = body["token"].as_str().unwrap().to_string();
    (app, token)
}

/// 管理员创建一个成员，返回成员 user_id。
pub async fn create_member(app: &TestApp, token: &str, employee_no: &str, email: &str) -> String {
    let body = json!({
        "employee_no": employee_no,
        "email": email,
        "display_name": format!("成员{employee_no}"),
        "kdf_salt": b64(&[0x21u8; 16]),
        "kdf_params": {"m": 65536, "t": 3, "p": 1},
        "auth_key": b64(&MEMBER_PASSWORD),
        "public_key": b64(&[0x41u8; 32]),
        "enc_private_key": b64(&[0x42u8; 73]),
        "enc_master_for_recovery": b64(&[0x43u8; 73]),
        "recovery_proof": b64(&[0x45u8; 32]),
    });
    let (status, resp) = send(&app.router, post_auth("/api/v1/users", &body, token)).await;
    assert_eq!(status, StatusCode::CREATED, "创建成员失败：{resp}");
    resp["id"].as_str().unwrap().to_string()
}

/// 创建一个空间，返回 space_id。
pub async fn create_space(app: &TestApp, token: &str, name: &str) -> String {
    let space_id = uuid::Uuid::new_v4().to_string();
    let body = json!({
        "id": space_id,
        "name_enc": b64(name.as_bytes()),
        "key_version": 1,
        "enc_space_key": b64(&[0x51u8; 105]),
    });
    let (status, resp) = send(&app.router, post_auth("/api/v1/spaces", &body, token)).await;
    assert_eq!(status, StatusCode::CREATED, "创建空间失败：{resp}");
    space_id
}

/// 创建一张卡片，返回 (item_id, seq)。
pub async fn create_item(
    app: &TestApp,
    token: &str,
    space_id: &str,
    payload: &str,
) -> (String, i64) {
    let item_id = uuid::Uuid::new_v4().to_string();
    let body = json!({
        "id": item_id,
        "space_id": space_id,
        "blob_enc": b64(payload.as_bytes()),
        "key_version": 1,
    });
    let (status, resp) = send(&app.router, post_auth("/api/v1/items", &body, token)).await;
    assert_eq!(status, StatusCode::CREATED, "创建卡片失败：{resp}");
    (item_id, resp["seq"].as_i64().unwrap())
}
