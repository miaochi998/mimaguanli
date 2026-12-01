//! # pm-wasm
//!
//! Web 端绑定：把 `pm-crypto` / `pm-core` / `pm-client-core` 编译成 WASM 给浏览器用。
//!
//! # 与桌面端的差异
//!
//! - 桌面端：密钥在 Rust 进程里，前端通过 IPC 拿打码后的数据，拿不到密钥。
//! - Web 端：WASM 与页面同在一个进程，**密钥在 WASM 线性内存中，JS 侧无法直接读取**
//!   （只能通过我们显式导出的方法）。这是浏览器能做到的最好隔离。
//!
//! 因此 Web 端的安全加固（严格 CSP、零第三方脚本、纯文本渲染）比桌面端更关键：
//! 一旦发生 XSS，攻击者可以调我们的导出方法把明文读走。

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use pm_client_core::{ItemPlain, Session, SpaceEnvelope, SyncBatch, UnlockBundle};
use pm_core::Role;
use pm_crypto::kdf::KdfParams;
use serde::Deserialize;
use uuid::Uuid;
use wasm_bindgen::prelude::*;

fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD
        .decode(s)
        .map_err(|_| "非法 base64url".to_string())
}

fn b64_encode(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(b)
}

fn js_err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

// ---------------------------------------------------------------------------
// 解锁包（与桌面端 app_login 的构造逻辑一致）
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct KdfParamsJson {
    m: u32,
    t: u32,
    p: u32,
}

#[derive(Debug, Deserialize)]
struct SpaceJson {
    id: String,
    name_enc: String,
    role: String,
    key_version: u32,
    locked: bool,
    enc_space_key: String,
}

#[derive(Debug, Deserialize)]
struct BundleJson {
    user_id: String,
    kdf_salt: String,
    kdf_params: KdfParamsJson,
    enc_private_key: String,
    spaces: Vec<SpaceJson>,
}

// ---------------------------------------------------------------------------
// 会话
// ---------------------------------------------------------------------------

/// 生成注册所需的全部材料（首个管理员初始化时调用）。
///
/// 返回 JSON：
/// ```json
/// { "id","salt","kdf_params","auth_key","public_key","enc_private_key",
///   "enc_master_for_recovery","recovery_proof","recovery_code" }
/// ```
///
/// `recovery_code` 必须让用户抄下来——主密码忘了它是唯一的生路。
#[wasm_bindgen]
pub fn make_register_material(password: &str) -> Result<String, JsValue> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use data_encoding::BASE32_NOPAD;

    let user_id = Uuid::new_v4();
    let salt: [u8; 16] = pm_crypto::random_bytes();
    let params = KdfParams::DEFAULT;

    let mk =
        pm_crypto::kdf::derive_master_key(password.as_bytes(), &salt, params).map_err(js_err)?;
    let auth_key = pm_crypto::kdf::derive_auth_key(&mk).map_err(js_err)?;
    let enc_key = pm_crypto::kdf::derive_enc_key(&mk).map_err(js_err)?;

    let keypair = pm_crypto::KeyPair::generate();
    let enc_private_key =
        pm_crypto::aead::seal(&enc_key, pm_crypto::aad::privkey(), &keypair.secret_bytes())
            .map_err(js_err)?;

    let recovery_code: [u8; 32] = pm_crypto::random_bytes();
    let recovery_key = pm_crypto::kdf::derive_recovery_key(&recovery_code).map_err(js_err)?;
    let enc_master_for_recovery = pm_crypto::aead::seal(
        &recovery_key,
        &pm_crypto::aad::recovery_blob(&user_id.to_string()),
        &enc_key,
    )
    .map_err(js_err)?;
    let recovery_proof = pm_crypto::kdf::derive_recovery_proof(&recovery_key).map_err(js_err)?;

    // 恢复码用 base32 展示：无歧义、方便手抄；每 5 个字符一组的可读形式留给 UI 处理
    let code_b32 = BASE32_NOPAD.encode(&recovery_code);

    let out = serde_json::json!({
        "id": user_id.to_string(),
        "salt": URL_SAFE_NO_PAD.encode(salt),
        "kdf_params": {"m": params.m_cost, "t": params.t_cost, "p": params.p_cost},
        "auth_key": URL_SAFE_NO_PAD.encode(auth_key),
        "public_key": URL_SAFE_NO_PAD.encode(keypair.public_bytes()),
        "enc_private_key": URL_SAFE_NO_PAD.encode(enc_private_key),
        "enc_master_for_recovery": URL_SAFE_NO_PAD.encode(enc_master_for_recovery),
        "recovery_proof": URL_SAFE_NO_PAD.encode(recovery_proof),
        "recovery_code": code_b32,
    });

    serde_json::to_string(&out).map_err(js_err)
}

/// 一次 Argon2id 的中间产物：登录用它拿 auth_key，解锁用它解私钥。
///
/// 浏览器里 Argon2id(64 MiB / 3 轮) 约 1~2 秒。如果登录和解锁各算一次，
/// 用户就要等 2~4 秒。所以先算一次，把结果留在这里。
#[wasm_bindgen]
pub struct PreAuth {
    enc_key: [u8; 32],
    cache_key: [u8; 32],
    auth_key_b64: String,
}

#[wasm_bindgen]
impl PreAuth {
    /// 用于 POST /auth/login 的 auth_key（base64url）。
    #[wasm_bindgen(getter)]
    pub fn auth_key(&self) -> String {
        self.auth_key_b64.clone()
    }
}

/// 派生一次，得到登录与解锁都要用的东西。
#[wasm_bindgen]
pub fn pre_derive(
    password: &str,
    salt_b64: &str,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<PreAuth, JsValue> {
    let salt_vec = b64_decode(salt_b64).map_err(js_err)?;
    let salt: [u8; 16] = salt_vec
        .as_slice()
        .try_into()
        .map_err(|_| js_err("kdf_salt 长度不对"))?;

    let params = KdfParams {
        m_cost,
        t_cost,
        p_cost,
    };

    let mk =
        pm_crypto::kdf::derive_master_key(password.as_bytes(), &salt, params).map_err(js_err)?;
    let enc_key = pm_crypto::kdf::derive_enc_key(&mk).map_err(js_err)?;
    let cache_key = pm_crypto::kdf::derive_cache_key(&mk).map_err(js_err)?;
    let auth_key = pm_crypto::kdf::derive_auth_key(&mk).map_err(js_err)?;

    Ok(PreAuth {
        enc_key,
        cache_key,
        auth_key_b64: b64_encode(&auth_key),
    })
}

/// 用 [`pre_derive`] 的结果解锁，不再重复计算 Argon2id。
#[wasm_bindgen]
pub fn unlock_with_preauth(pre: PreAuth, bundle_json: &str) -> Result<WebVault, JsValue> {
    let b: BundleJson = serde_json::from_str(bundle_json).map_err(js_err)?;

    let mut spaces = Vec::with_capacity(b.spaces.len());
    for s in &b.spaces {
        spaces.push(SpaceEnvelope {
            id: s.id.parse().map_err(|_| js_err("空间 id 非法"))?,
            name_enc: b64_decode(&s.name_enc).map_err(js_err)?,
            role: Role::parse(&s.role),
            key_version: s.key_version,
            locked: s.locked,
            enc_space_key: b64_decode(&s.enc_space_key).map_err(js_err)?,
        });
    }

    let bundle = UnlockBundle {
        user_id: b.user_id,
        kdf_salt: [0u8; 16], // 已不需要再派生
        kdf_params: KdfParams {
            m_cost: 0,
            t_cost: 0,
            p_cost: 0,
        },
        enc_private_key: b64_decode(&b.enc_private_key).map_err(js_err)?,
        spaces,
    };

    let session = Session::unlock_with_keys(pre.enc_key, pre.cache_key, bundle).map_err(js_err)?;

    Ok(WebVault {
        session,
        email: String::new(),
        display_name: String::new(),
    })
}

/// 从主密码派生 auth_key（登录前调用），返回 base64url。
///
/// 这是唯一会把主密码送进 WASM 的地方；主密码不会离开浏览器进程。
/// Argon2id 64 MiB / 3 轮在普通笔记本上约 1~2 秒，UI 必须显示进度。
#[wasm_bindgen]
pub fn derive_auth_key(
    password: &str,
    salt_b64: &str,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<String, JsValue> {
    let salt_vec = b64_decode(salt_b64).map_err(js_err)?;
    let salt: [u8; 16] = salt_vec
        .as_slice()
        .try_into()
        .map_err(|_| js_err("kdf_salt 长度不对"))?;

    let params = KdfParams {
        m_cost,
        t_cost,
        p_cost,
    };

    let mk =
        pm_crypto::kdf::derive_master_key(password.as_bytes(), &salt, params).map_err(js_err)?;
    let auth_key = pm_crypto::kdf::derive_auth_key(&mk).map_err(js_err)?;
    Ok(b64_encode(&auth_key))
}

/// 本地预览解析（不需要网络，也不需要解锁），返回 JSON 分组数组。
///
/// 放在顶层而不是 `WebVault` 的关联函数里：wasm-bindgen 不支持无 `self` 的关联函数。
#[wasm_bindgen]
pub fn parse_preview(raw: &str, title: &str) -> Result<String, JsValue> {
    let mut parsed = pm_core::parse(raw);
    if !title.trim().is_empty() {
        parsed.title = Some(title.to_string());
    }
    let (sections, _) = pm_client_core::view::build_sections(&parsed);
    serde_json::to_string(&sections).map_err(js_err)
}

#[wasm_bindgen]
pub struct WebVault {
    session: Session,
    email: String,
    display_name: String,
}

/// 用主密码解锁，返回会话对象。
///
/// `bundle_json` 由 JS 从登录响应构造（与服务端 `/auth/login` 的返回字段一致）。
#[wasm_bindgen]
pub fn unlock(password: &str, bundle_json: &str) -> Result<WebVault, JsValue> {
    let b: BundleJson = serde_json::from_str(bundle_json).map_err(js_err)?;

    let salt_vec = b64_decode(&b.kdf_salt).map_err(js_err)?;
    let salt: [u8; 16] = salt_vec
        .as_slice()
        .try_into()
        .map_err(|_| js_err("kdf_salt 长度不对"))?;

    let params = KdfParams {
        m_cost: b.kdf_params.m,
        t_cost: b.kdf_params.t,
        p_cost: b.kdf_params.p,
    };

    let mut spaces = Vec::with_capacity(b.spaces.len());
    for s in &b.spaces {
        spaces.push(SpaceEnvelope {
            id: s.id.parse().map_err(|_| js_err("空间 id 非法"))?,
            name_enc: b64_decode(&s.name_enc).map_err(js_err)?,
            role: Role::parse(&s.role),
            key_version: s.key_version,
            locked: s.locked,
            enc_space_key: b64_decode(&s.enc_space_key).map_err(js_err)?,
        });
    }

    let bundle = UnlockBundle {
        user_id: b.user_id,
        kdf_salt: salt,
        kdf_params: params,
        enc_private_key: b64_decode(&b.enc_private_key).map_err(js_err)?,
        spaces,
    };

    let session = Session::unlock(password, bundle).map_err(js_err)?;

    Ok(WebVault {
        session,
        email: String::new(),
        display_name: String::new(),
    })
}

#[wasm_bindgen]
impl WebVault {
    /// 设置用于展示的用户信息（登录响应里的）。
    pub fn set_identity(&mut self, email: &str, display_name: &str) {
        self.email = email.to_string();
        self.display_name = display_name.to_string();
    }

    /// 合并一批同步数据（服务端 `/sync/changes` 的原始 JSON）。
    pub fn apply_sync(&mut self, batch_json: &str) -> Result<(), JsValue> {
        let batch: SyncBatch = serde_json::from_str(batch_json).map_err(js_err)?;
        self.session.apply_sync(batch).map_err(js_err)
    }

    /// 当前同步游标。
    pub fn last_seq(&self) -> f64 {
        self.session.last_seq() as f64
    }

    pub fn item_count(&self) -> usize {
        self.session.items().len()
    }

    /// 会话信息（空间列表等），JSON。
    pub fn session_info(&self) -> Result<String, JsValue> {
        let info =
            pm_client_core::view::session_info(&self.session, &self.email, &self.display_name);
        serde_json::to_string(&info).map_err(js_err)
    }

    /// 搜索，返回 JSON 数组。
    pub fn search(&self, query: &str, space_id: Option<String>) -> Result<String, JsValue> {
        let filtered: Vec<pm_core::Item> = match space_id.as_deref() {
            Some(sid) if !sid.is_empty() => {
                let target: Uuid = sid.parse().map_err(|_| js_err("空间 id 非法"))?;
                self.session
                    .items()
                    .iter()
                    .filter(|i| i.space_id == target)
                    .cloned()
                    .collect()
            }
            _ => self.session.items().to_vec(),
        };

        let views: Vec<pm_client_core::view::ItemView> = if query.trim().is_empty() {
            filtered
                .iter()
                .map(|i| pm_client_core::view::item_view(&self.session, i))
                .collect()
        } else {
            let index = pm_core::SearchIndex::build(&filtered);
            index
                .search(query)
                .iter()
                .map(|h| pm_client_core::view::item_view(&self.session, &filtered[h.item_pos]))
                .collect()
        };

        serde_json::to_string(&views).map_err(js_err)
    }

    /// 卡片详情，JSON；不存在返回空串。
    pub fn detail(&self, id: &str) -> Result<String, JsValue> {
        let target: Uuid = id.parse().map_err(|_| js_err("卡片 id 非法"))?;
        match self.session.items().iter().find(|i| i.id == target) {
            Some(item) => {
                let d = pm_client_core::view::item_detail(&self.session, item);
                serde_json::to_string(&d).map_err(js_err)
            }
            None => Ok(String::new()),
        }
    }

    /// 取某个字段的明文。**每次调用都应触发一次审计上报。**
    pub fn reveal(
        &self,
        id: &str,
        section_idx: usize,
        field_idx: usize,
    ) -> Result<String, JsValue> {
        let target: Uuid = id.parse().map_err(|_| js_err("卡片 id 非法"))?;
        let item = self
            .session
            .items()
            .iter()
            .find(|i| i.id == target)
            .ok_or_else(|| js_err("卡片不存在"))?;

        let parsed = item.parsed();
        let (_, refs) = pm_client_core::view::build_sections(&parsed);

        refs.get(section_idx)
            .and_then(|s| s.get(field_idx))
            .map(|f| f.value.clone())
            .ok_or_else(|| js_err("字段不存在"))
    }

    /// 加密一张卡片，返回 base64url 密文，可直接 POST /items。
    pub fn encrypt_item(
        &self,
        space_id: &str,
        item_id: &str,
        title: &str,
        raw_text: &str,
    ) -> Result<String, JsValue> {
        let sid: Uuid = space_id.parse().map_err(|_| js_err("空间 id 非法"))?;
        let iid: Uuid = item_id.parse().map_err(|_| js_err("卡片 id 非法"))?;

        let plain = ItemPlain::new(title, raw_text);
        let blob = self
            .session
            .encrypt_item(sid, iid, &plain)
            .map_err(js_err)?;

        Ok(b64_encode(&blob))
    }

    /// 生成创建空间所需的密文材料，返回 JSON：
    /// `{ id, name_enc, key_version, enc_space_key }`
    ///
    /// 客户端负责生成空间密钥并用**自己的公钥**封装——服务端永远看不到它。
    pub fn prepare_space(&self, space_id: &str, name: &str) -> Result<String, JsValue> {
        let sid: Uuid = space_id.parse().map_err(|_| js_err("空间 id 非法"))?;

        // 空间密钥：随机 32 字节
        let space_key: [u8; 32] = pm_crypto::random_bytes();

        // 空间名用空间密钥加密
        let name_enc = pm_crypto::aead::seal(
            &space_key,
            &pm_crypto::aad::space(&sid.to_string()),
            name.as_bytes(),
        )
        .map_err(js_err)?;

        // 空间密钥用创建者自己的公钥封装
        let enc_space_key = pm_crypto::wrap::wrap_space_key(
            &self.session.public_key(),
            &space_key,
            &pm_crypto::aad::wrap(&sid.to_string(), self.session.user_id(), 1),
        )
        .map_err(js_err)?;

        let out = serde_json::json!({
            "id": sid.to_string(),
            "name_enc": b64_encode(&name_enc),
            "key_version": 1,
            "enc_space_key": b64_encode(&enc_space_key),
        });

        serde_json::to_string(&out).map_err(js_err)
    }

    /// 空间当前的密钥版本（创建卡片时要一起提交）。
    pub fn space_key_version(&self, space_id: &str) -> Result<u32, JsValue> {
        let sid: Uuid = space_id.parse().map_err(|_| js_err("空间 id 非法"))?;
        self.session
            .spaces()
            .find(|s| s.id == sid)
            .map(|s| s.key_version)
            .ok_or_else(|| js_err("空间不存在"))
    }
}
