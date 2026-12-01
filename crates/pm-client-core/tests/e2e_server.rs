//! 端到端联调测试：**真实启动 pm-server 进程**，用真实的 HTTP 协议跑通全流程。
//!
//! 这个测试存在的意义：客户端与服务端是分别实现的，两边各自单测都过，
//! 但字段名、编码、AAD 上下文任何一处对不上，联调时才会炸。
//!
//! 覆盖：注册 → 登录 → 建空间 → 建卡 → 增量同步 → 解密还原。

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use pm_client_core::vault::b64_encode;
use pm_client_core::{ItemPlain, Session, SpaceEnvelope, UnlockBundle};
use pm_core::Role;
use pm_crypto::{aad, aead, kdf, wrap, KdfParams, KeyPair};
use reqwest::Client;
use serde_json::{json, Value};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

struct Server {
    child: Child,
    base: String,
    dir: std::path::PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start_server() -> Server {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let bin = format!("{manifest}/../../target/debug/pm-server");

    let port = 18100 + (std::process::id() % 700) as u16;
    let dir = std::env::temp_dir().join(format!("pm-e2e-{port}"));

    let child = Command::new(&bin)
        .env("PM_DATA_DIR", &dir)
        .env("PM_LISTEN_ADDR", format!("127.0.0.1:{port}"))
        .env("PM_LOG_LEVEL", "error")
        .env("PM_LOG_FORMAT", "text")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("启动 pm-server 失败（{bin}）：{e}"));

    Server {
        child,
        base: format!("http://127.0.0.1:{port}"),
        dir,
    }
}

async fn wait_ready(base: &str) {
    let c = Client::new();
    for _ in 0..100 {
        if let Ok(r) = c.get(format!("{base}/healthz")).send().await {
            if r.status().is_success() {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("服务端未能在 10 秒内就绪");
}

/// 完整的密钥材料（模拟用户注册时的客户端行为）。
struct Keys {
    salt: [u8; 16],
    params: KdfParams,
    auth_key_b64: String,
    public_key: Vec<u8>,
    enc_private_key: Vec<u8>,
    enc_master_for_recovery: Vec<u8>,
    recovery_proof: Vec<u8>,
    keypair: KeyPair,
}

fn make_keys() -> Keys {
    let salt = [0x11u8; 16];
    // 用与服务端校验下限一致的真实参数，避免被服务端拒绝
    let params = KdfParams {
        m_cost: 65536,
        t_cost: 3,
        p_cost: 1,
    };

    let mk = kdf::derive_master_key(PASSWORD.as_bytes(), &salt, params).unwrap();
    let auth_key = kdf::derive_auth_key(&mk).unwrap();
    let enc_key = kdf::derive_enc_key(&mk).unwrap();

    let keypair = KeyPair::generate();
    let enc_private_key = aead::seal(&enc_key, aad::privkey(), &keypair.secret_bytes()).unwrap();

    let recovery_code = [0x55u8; 32];
    let recovery_key = kdf::derive_recovery_key(&recovery_code).unwrap();
    let enc_master_for_recovery =
        aead::seal(&recovery_key, &aad::recovery_blob("u"), &enc_key).unwrap();
    let recovery_proof = kdf::derive_recovery_proof(&recovery_key).unwrap();

    Keys {
        salt,
        params,
        auth_key_b64: b64_encode(&auth_key),
        public_key: keypair.public_bytes().to_vec(),
        enc_private_key,
        enc_master_for_recovery,
        recovery_proof: recovery_proof.to_vec(),
        keypair,
    }
}

#[tokio::test]
async fn 客户端与服务端完整联调() {
    let server = start_server();
    wait_ready(&server.base).await;
    let http = Client::new();
    let keys = make_keys();

    // ---------------- 1. 注册首个管理员 ----------------
    let reg = http
        .post(format!("{}/api/v1/auth/register", server.base))
        .json(&json!({
            "employee_no": "001",
            "email": "zhang@bonnei.com",
            "display_name": "张三",
            "kdf_salt": b64_encode(&keys.salt),
            "kdf_params": {"m": keys.params.m_cost, "t": keys.params.t_cost, "p": keys.params.p_cost},
            "auth_key": keys.auth_key_b64,
            "public_key": b64_encode(&keys.public_key),
            "enc_private_key": b64_encode(&keys.enc_private_key),
            "enc_master_for_recovery": b64_encode(&keys.enc_master_for_recovery),
            "recovery_proof": b64_encode(&keys.recovery_proof),
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(
        reg.status(),
        201,
        "注册失败：{}",
        reg.text().await.unwrap_or_default()
    );

    // ---------------- 2. prelogin 拿盐 ----------------
    let pre: Value = http
        .post(format!("{}/api/v1/auth/prelogin", server.base))
        .json(&json!({"email": "zhang@bonnei.com"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let salt_vec = pm_client_core::vault::b64_decode(pre["kdf_salt"].as_str().unwrap()).unwrap();
    assert_eq!(salt_vec.len(), 16);
    assert_eq!(pre["kdf_params"]["m"], 65536);

    // ---------------- 3. 登录 ----------------
    let login_resp = http
        .post(format!("{}/api/v1/auth/login", server.base))
        .json(&json!({
            "email": "zhang@bonnei.com",
            "auth_key": keys.auth_key_b64,
            "device": {"name": "e2e", "os": "macos", "device_type": "desktop"}
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(login_resp.status(), 200, "登录失败");
    let login: Value = login_resp.json().await.unwrap();
    let token = login["token"].as_str().unwrap().to_string();
    let user_id = login["user"]["id"].as_str().unwrap().to_string();
    assert_eq!(login["spaces"].as_array().unwrap().len(), 0);

    // ---------------- 4. 建空间（客户端加密 + 封装密钥） ----------------
    let space_id = Uuid::new_v4();
    let space_key = [0x77u8; 32];
    let enc_space_key = wrap::wrap_space_key(
        &keys.keypair.public_bytes(),
        &space_key,
        &aad::wrap(&space_id.to_string(), &user_id, 1),
    )
    .unwrap();
    let name_enc = aead::seal(
        &space_key,
        &aad::space(&space_id.to_string()),
        "财务".as_bytes(),
    )
    .unwrap();

    let created = http
        .post(format!("{}/api/v1/spaces", server.base))
        .bearer_auth(&token)
        .json(&json!({
            "id": space_id.to_string(),
            "name_enc": b64_encode(&name_enc),
            "key_version": 1,
            "enc_space_key": b64_encode(&enc_space_key),
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(
        created.status(),
        201,
        "建空间失败：{}",
        created.text().await.unwrap_or_default()
    );

    // ---------------- 5. 建卡 ----------------
    let item_id = Uuid::new_v4();
    let plain = ItemPlain::new(
        "磐实新材料支付宝",
        "账户名称:濮阳某某新材料有限公司\n登录密码：bbbbbbbbbbbb",
    );
    let blob = aead::seal(
        &space_key,
        &aad::item(&space_id.to_string(), &item_id.to_string(), 1),
        &serde_json::to_vec(&plain).unwrap(),
    )
    .unwrap();

    let created_item = http
        .post(format!("{}/api/v1/items", server.base))
        .bearer_auth(&token)
        .json(&json!({
            "id": item_id.to_string(),
            "space_id": space_id.to_string(),
            "blob_enc": b64_encode(&blob),
            "key_version": 1,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(
        created_item.status(),
        201,
        "建卡失败：{}",
        created_item.text().await.unwrap_or_default()
    );

    // ---------------- 6. 增量同步 ----------------
    let sync: Value = http
        .get(format!(
            "{}/api/v1/sync/changes?since=0&limit=200",
            server.base
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(sync["items"].as_array().unwrap().len(), 1);
    assert_eq!(sync["spaces"].as_array().unwrap().len(), 1);
    assert_eq!(sync["members"].as_array().unwrap().len(), 1);
    assert!(sync["next_seq"].as_i64().unwrap() > 0);

    // ---------------- 7. 用客户端核心解锁并解密 ----------------
    let bundle = UnlockBundle {
        user_id: user_id.clone(),
        kdf_salt: keys.salt,
        kdf_params: keys.params,
        enc_private_key: keys.enc_private_key.clone(),
        spaces: vec![SpaceEnvelope {
            id: space_id,
            name_enc: name_enc.clone(),
            role: Role::Write,
            key_version: 1,
            locked: false,
            enc_space_key: enc_space_key.clone(),
        }],
    };

    let mut session = Session::unlock(PASSWORD, bundle).expect("解锁失败");
    assert_eq!(
        session
            .spaces()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        vec!["财务"],
        "空间名解密失败"
    );

    // 真实反序列化服务端返回的同步包
    let batch: pm_client_core::SyncBatch =
        serde_json::from_value(sync).expect("同步包反序列化失败");
    session.apply_sync(batch).expect("同步合并失败");

    assert_eq!(session.items().len(), 1, "同步后应有 1 张卡片");
    let item = &session.items()[0];
    assert_eq!(item.title, "磐实新材料支付宝");
    assert!(
        item.raw_text.contains("bbbbbbbbbbbb"),
        "卡片的加密内容解密后与原文不符：{}",
        item.raw_text
    );

    // ---------------- 8. 解析与打码也跑一遍 ----------------
    let parsed = item.parsed();
    use pm_core::FieldKind;
    let pw = parsed
        .fields
        .iter()
        .find(|f| f.kind == FieldKind::Password)
        .expect("应识别出登录密码");
    assert_eq!(pw.value, "bbbbbbbbbbbb");
    assert_eq!(pm_core::mask(pw.kind, &pw.value), "********");
}
