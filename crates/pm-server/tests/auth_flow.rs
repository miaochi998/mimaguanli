//! M2 验收：用真实的 HTTP 请求跑通「注册 → 登录 → 拿空间列表」。
//!
//! 不监听真实端口，用 tower 的 oneshot 直接打到路由上。
//! 数据库用临时目录，每个测试独立。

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

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

struct TestApp {
    router: Router,
    db: Db,
    dir: std::path::PathBuf,
}

impl TestApp {
    /// 直接访问数据库，用于断言副作用（如审计日志）。
    fn db(&self) -> Db {
        self.db.clone()
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn new_app() -> TestApp {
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

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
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

fn post_json(uri: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap()
}

fn post_login(body: &Value) -> Request<Body> {
    let mut req = post_json("/api/v1/auth/login", body);
    // login 需要 ConnectInfo（用于 IP 限速），测试里人工注入
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 12345))));
    req
}

fn get_with_token(uri: &str, token: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method("GET").uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    builder.body(Body::empty()).unwrap()
}

const PASSWORD_BYTES: [u8; 32] = [0x22; 32];

fn register_body() -> Value {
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

fn login_body() -> Value {
    json!({
        "email": "zhang@bonnei.com",
        "auth_key": b64(&PASSWORD_BYTES),
        "device": {"name": "测试机", "os": "macos", "device_type": "desktop"}
    })
}

/// 注册第一个管理员，返回 (TestApp, 注册响应)
async fn setup() -> (TestApp, Value) {
    let app = new_app();
    let (status, body) = send(
        &app.router,
        post_json("/api/v1/auth/register", &register_body()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "注册应成功，实际：{body}");
    (app, body)
}

#[tokio::test]
async fn 健康检查返回_ok() {
    let app = new_app();
    let (status, body) = send(&app.router, get_with_token("/healthz", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["db"], "ok");
    assert!(body["version"].is_string());
}

#[tokio::test]
async fn 空库可注册首个管理员且只允许一次() {
    let (app, body) = setup().await;
    assert_eq!(body["role"], "admin");

    // 第二次注册必须被拒绝
    let (status, err) = send(
        &app.router,
        post_json("/api/v1/auth/register", &register_body()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "自助注册应已关闭：{err}");
    assert_eq!(err["error"]["code"], "registration_closed");
}

#[tokio::test]
async fn prelogin_返回已注册账号的盐() {
    let (app, _) = setup().await;

    let (status, body) = send(
        &app.router,
        post_json(
            "/api/v1/auth/prelogin",
            &json!({"email": "Zhang@Bonnei.com"}),
        ),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    // 邮箱大小写不敏感：注册时统一小写存储
    assert_eq!(body["kdf_salt"], b64(&[0x11u8; 16]));
    assert_eq!(body["kdf_params"]["m"], 65536);
    assert_eq!(body["totp_required"], false);
}

#[tokio::test]
async fn prelogin_对未注册邮箱返回假盐以防枚举() {
    let app = new_app(); // 空库

    let (status, body) = send(
        &app.router,
        post_json("/api/v1/auth/prelogin", &json!({"email": "nobody@x.com"})),
    )
    .await;

    // 关键：必须是 200 + 长度为 16 字节的盐，不能是 404
    assert_eq!(status, StatusCode::OK, "不应泄露邮箱是否存在");
    let salt = body["kdf_salt"].as_str().unwrap();
    assert_eq!(
        salt.len(),
        22,
        "16 字节 base64url 无填充应为 22 字符，实际 {salt}"
    );
}

#[tokio::test]
async fn 完整链路_注册到登录到取空间() {
    let (app, _) = setup().await;

    // 登录
    let (status, body) = send(&app.router, post_login(&login_body())).await;
    assert_eq!(status, StatusCode::OK, "登录应成功：{body}");

    let token = body["token"].as_str().expect("应返回 token");
    assert!(!token.is_empty());
    assert_eq!(body["user"]["display_name"], "张三");
    assert_eq!(body["user"]["role"], "admin");
    assert!(body["user"]["enc_private_key"].is_string());
    assert_eq!(body["spaces"].as_array().unwrap().len(), 0, "M2 尚无空间");
    assert!(body["expires_at"].is_string());

    // 用 token 取 me
    let (status, me) = send(&app.router, get_with_token("/api/v1/auth/me", Some(token))).await;
    assert_eq!(status, StatusCode::OK, "取 me 失败：{me}");
    assert_eq!(me["user"]["employee_no"], "001");
    assert_eq!(me["spaces"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn 错误凭证被拒绝() {
    let (app, _) = setup().await;

    let mut body = login_body();
    body["auth_key"] = json!(b64(&[0x99u8; 32])); // 错误密码派生值

    let (status, resp) = send(&app.router, post_login(&body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(resp["error"]["code"], "invalid_credentials");
}

#[tokio::test]
async fn 无token访问_me_被拒绝() {
    let app = new_app();
    let (status, _) = send(&app.router, get_with_token("/api/v1/auth/me", None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn 伪造token_被拒绝() {
    let (app, _) = setup().await;
    let (status, _) = send(
        &app.router,
        get_with_token("/api/v1/auth/me", Some("this-token-is-fake")),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn 登出后token立即失效() {
    let (app, _) = setup().await;

    let (status, body) = send(&app.router, post_login(&login_body())).await;
    assert_eq!(status, StatusCode::OK);
    let token = body["token"].as_str().unwrap().to_string();

    // 登出
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/logout")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let (status, _) = send(&app.router, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // 再用旧 token
    let (status, _) = send(&app.router, get_with_token("/api/v1/auth/me", Some(&token))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "登出后 token 必须失效");
}

#[tokio::test]
async fn 连续失败会锁定账号() {
    let (app, _) = setup().await;

    let mut bad = login_body();
    bad["auth_key"] = json!(b64(&[0x99u8; 32]));

    // 前 5 次都是 401
    for i in 0..5 {
        let (status, _) = send(&app.router, post_login(&bad)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "第 {i} 次应为 401");
    }

    // 第 6 次：即使密码正确，也应被锁定
    let (status, body) = send(&app.router, post_login(&login_body())).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "应已锁定：{body}");
    assert_eq!(body["error"]["code"], "rate_limited");
}

#[tokio::test]
async fn 请求体字段缺失返回_400() {
    let app = new_app();
    let (status, _) = send(
        &app.router,
        post_json("/api/v1/auth/register", &json!({"employee_no": "001"})),
    )
    .await;
    // axum 的 Json 拒绝会返回 422/400；这里只要求不是 5xx 且不是成功
    assert!(
        status == StatusCode::UNPROCESSABLE_ENTITY || status == StatusCode::BAD_REQUEST,
        "字段缺失应被拒绝，实际 {status}"
    );
}

#[tokio::test]
async fn 弱_kdf_参数被拒绝() {
    let app = new_app();

    let mut body = register_body();
    // 把内存开销压到 8 KiB：这会让 Argon2id 几乎不耗成本，
    // 弱主密码瞬间可爆破，而表面上一切正常。
    body["kdf_params"] = json!({"m": 8, "t": 1, "p": 1});

    let (status, resp) = send(&app.router, post_json("/api/v1/auth/register", &body)).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "弱 KDF 参数必须被拒绝：{resp}"
    );
    assert_eq!(resp["error"]["code"], "bad_request");
}

#[tokio::test]
async fn 恢复密钥密文过短被拒绝() {
    let app = new_app();

    let mut body = register_body();
    body["enc_master_for_recovery"] = json!(b64(&[0x55u8; 10]));

    let (status, resp) = send(&app.router, post_json("/api/v1/auth/register", &body)).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "过短的封装密文必须被拒绝：{resp}"
    );
}

#[tokio::test]
async fn 登录失败会写入审计日志() {
    let (app, _) = setup().await;

    let mut bad = login_body();
    bad["auth_key"] = json!(b64(&[0x99u8; 32]));
    let _ = send(&app.router, post_login(&bad)).await;

    // 审计表里应有 login.fail 记录
    let db = app.db();
    let count: i64 = db
        .call(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action = 'login.fail'",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert!(count >= 1, "登录失败必须留审计，实际 {count} 条");
}
