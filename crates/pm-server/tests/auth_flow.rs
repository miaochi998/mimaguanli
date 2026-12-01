//! M2 验收：注册 / 登录 / 会话的完整链路。

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::*;
use serde_json::json;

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
    assert_eq!(body["kdf_salt"], b64(&[0x11u8; 16]));
    assert_eq!(body["kdf_params"]["m"], 65536);
    assert_eq!(body["totp_required"], false);
}

#[tokio::test]
async fn prelogin_对未注册邮箱返回假盐以防枚举() {
    let app = new_app();

    let (status, body) = send(
        &app.router,
        post_json("/api/v1/auth/prelogin", &json!({"email": "nobody@x.com"})),
    )
    .await;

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
    let (app, token) = setup_logged_in().await;

    let (status, body) = send(&app.router, post_login(&login_body())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["user"]["display_name"], "张三");
    assert_eq!(body["user"]["role"], "admin");
    assert_eq!(body["spaces"].as_array().unwrap().len(), 0);
    assert!(body["expires_at"].is_string());

    let (status, me) = send(&app.router, get_with_token("/api/v1/auth/me", Some(&token))).await;
    assert_eq!(status, StatusCode::OK, "取 me 失败：{me}");
    assert_eq!(me["user"]["employee_no"], "001");
}

#[tokio::test]
async fn 错误凭证被拒绝() {
    let (app, _) = setup().await;

    let mut body = login_body();
    body["auth_key"] = json!(b64(&[0x99u8; 32]));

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
    let (app, token) = setup_logged_in().await;

    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/logout")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let (status, _) = send(&app.router, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = send(&app.router, get_with_token("/api/v1/auth/me", Some(&token))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "登出后 token 必须失效");
}

#[tokio::test]
async fn 连续失败会锁定账号() {
    let (app, _) = setup().await;

    let mut bad = login_body();
    bad["auth_key"] = json!(b64(&[0x99u8; 32]));

    for i in 0..5 {
        let (status, _) = send(&app.router, post_login(&bad)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "第 {i} 次应为 401");
    }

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
    assert!(
        status == StatusCode::UNPROCESSABLE_ENTITY || status == StatusCode::BAD_REQUEST,
        "字段缺失应被拒绝，实际 {status}"
    );
}

#[tokio::test]
async fn 弱_kdf_参数被拒绝() {
    let app = new_app();

    let mut body = register_body();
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
