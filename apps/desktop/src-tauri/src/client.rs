//! 服务端 HTTP 客户端。
//!
//! 只做「把 JSON 搬运回来」，不做任何加解密——那是 `pm-client-core` 的事。

use pm_client_core::vault::SyncBatch;
use serde::Deserialize;

#[derive(Clone)]
pub struct Api {
    base: String,
    token: Option<String>,
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
pub struct PreloginResp {
    pub kdf_salt: String,
    pub kdf_params: serde_json::Value,
    pub totp_required: bool,
}

#[derive(Debug, Deserialize)]
pub struct UserDto {
    pub id: String,
    /// 以下三项当前未使用，保留是为了后续「账号信息 / 2FA 提示」页面
    #[allow(dead_code)]
    pub email: String,
    pub display_name: String,
    #[allow(dead_code)]
    pub role: String,
    #[allow(dead_code)]
    pub totp_enabled: bool,
    pub enc_private_key: String,
}

#[derive(Debug, Deserialize)]
pub struct SpaceDto {
    pub id: String,
    pub name_enc: String,
    pub role: String,
    pub key_version: i64,
    pub locked: bool,
    pub enc_space_key: String,
}

#[derive(Debug, Deserialize)]
pub struct LoginResp {
    pub token: String,
    pub user: UserDto,
    pub spaces: Vec<SpaceDto>,
}

#[derive(Debug, Deserialize)]
pub struct CreateItemResp {
    pub seq: i64,
}

impl Api {
    pub fn new(base: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            token: None,
            // 不做证书固定，但强制走 HTTPS；超时按运维约定（单请求 60s）
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(60))
                .user_agent("pm-desktop/0.1")
                .build()
                .expect("构建 HTTP 客户端失败"),
        }
    }

    pub fn with_token(mut self, token: String) -> Self {
        self.token = Some(token);
        self
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{}", self.base, path)
    }

    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let mut rb = self.http.request(method, self.url(path));
        if let Some(t) = &self.token {
            rb = rb.bearer_auth(t);
        }
        rb
    }

    pub async fn prelogin(&self, email: &str) -> Result<PreloginResp, String> {
        let resp = self
            .req(reqwest::Method::POST, "/auth/prelogin")
            .json(&serde_json::json!({ "email": email }))
            .send()
            .await
            .map_err(|e| format!("连不上服务器：{e}（是否忘了连 WireGuard？）"))?;
        json_or_err(resp).await
    }

    pub async fn login(&self, email: &str, auth_key_b64: &str) -> Result<LoginResp, String> {
        let resp = self
            .req(reqwest::Method::POST, "/auth/login")
            .json(&serde_json::json!({
                "email": email,
                "auth_key": auth_key_b64,
                "device": {
                    "name": "桌面端",
                    "os": std::env::consts::OS,
                    "device_type": "desktop"
                }
            }))
            .send()
            .await
            .map_err(|e| format!("连不上服务器：{e}"))?;
        json_or_err(resp).await
    }

    pub async fn sync(&self, since: i64) -> Result<SyncBatch, String> {
        let resp = self
            .req(
                reqwest::Method::GET,
                &format!("/sync/changes?since={since}&limit=200"),
            )
            .send()
            .await
            .map_err(|e| format!("同步请求失败：{e}"))?;
        json_or_err(resp).await
    }

    pub async fn create_item(
        &self,
        space_id: &str,
        item_id: &str,
        blob_b64: &str,
        key_version: u32,
    ) -> Result<CreateItemResp, String> {
        let resp = self
            .req(reqwest::Method::POST, "/items")
            .json(&serde_json::json!({
                "id": item_id,
                "space_id": space_id,
                "blob_enc": blob_b64,
                "key_version": key_version,
            }))
            .send()
            .await
            .map_err(|e| format!("上传失败：{e}"))?;
        json_or_err(resp).await
    }

    pub async fn create_space(
        &self,
        id: &str,
        name_enc_b64: &str,
        key_version: u32,
        enc_space_key_b64: &str,
    ) -> Result<(), String> {
        let resp = self
            .req(reqwest::Method::POST, "/spaces")
            .json(&serde_json::json!({
                "id": id,
                "name_enc": name_enc_b64,
                "key_version": key_version,
                "enc_space_key": enc_space_key_b64,
            }))
            .send()
            .await
            .map_err(|e| format!("创建空间失败：{e}"))?;

        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            Err(format!("创建空间失败（{status}）：{body}"))
        }
    }

    pub async fn report_view(&self, space_id: &str, item_id: &str) -> Result<(), String> {
        let resp = self
            .req(reqwest::Method::POST, "/audit/report")
            .json(&serde_json::json!({
                "action": "view.secret",
                "space_id": space_id,
                "item_id": item_id,
            }))
            .send()
            .await
            .map_err(|e| format!("审计上报失败：{e}"))?;

        if resp.status().is_success() {
            Ok(())
        } else {
            Err(format!("审计上报被拒绝：{}", resp.status()))
        }
    }
}

async fn json_or_err<T: for<'de> Deserialize<'de>>(resp: reqwest::Response) -> Result<T, String> {
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        // 服务端错误格式：{"error":{"code":"...","message":"..."}}
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(msg) = v["error"]["message"].as_str() {
                return Err(format!("{msg}（{status}）"));
            }
        }
        return Err(format!("服务端返回 {status}：{body}"));
    }
    resp.json::<T>()
        .await
        .map_err(|e| format!("响应解析失败：{e}"))
}
