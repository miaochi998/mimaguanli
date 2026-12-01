//! # pm-mobile
//!
//! 安卓端绑定：通过 uniffi 把 `pm-client-core` 暴露给 Kotlin。
//!
//! 与 Web 端（WASM）、桌面端（Tauri IPC）一样，**Kotlin 侧拿不到密钥**，
//! 只能拿到已经打好码的展示模型。
//!
//! # 能力范围（第一版）
//!
//! 支持：登录/解锁、搜索、看卡片、取单个字段明文、粘贴建卡。
//! 不支持：编辑/删除卡片、成员管理、密钥轮换、改主密码（都在桌面端）。

use std::sync::{Arc, Mutex};

use pm_client_core::view;
use pm_client_core::{ItemPlain, Session, SpaceEnvelope, SyncBatch, UnlockBundle};
use pm_core::Role;
use pm_crypto::kdf::KdfParams;
use serde::Deserialize;
use uuid::Uuid;

uniffi::setup_scaffolding!();

// ---------------------------------------------------------------------------
// 错误
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum MobileError {
    #[error("非法参数：{msg}")]
    BadArgument { msg: String },

    #[error("未解锁")]
    Locked,

    #[error("解密失败：{msg}")]
    Crypto { msg: String },

    #[error("数据格式错误：{msg}")]
    Serialization { msg: String },
}

fn err(msg: impl std::fmt::Display) -> MobileError {
    MobileError::Crypto {
        msg: msg.to_string(),
    }
}

// ---------------------------------------------------------------------------
// 解锁包 DTO（与桌面/Web 的 bundle_json 完全一致）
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

fn b64_decode(s: &str) -> Result<Vec<u8>, MobileError> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    URL_SAFE_NO_PAD.decode(s).map_err(|_| MobileError::BadArgument {
        msg: "非法 base64url".into(),
    })
}

fn b64_encode(b: &[u8]) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    URL_SAFE_NO_PAD.encode(b)
}

// ---------------------------------------------------------------------------
// 会话
// ---------------------------------------------------------------------------

#[derive(uniffi::Object)]
pub struct MobileVault {
    session: Mutex<Session>,
    /// (email, display_name)，由 Kotlin 登录后写入，仅用于展示
    identity: Mutex<(String, String)>,
}

#[uniffi::export]
impl MobileVault {
    /// 用主密码解锁。
    #[uniffi::constructor]
    pub fn unlock(password: String, bundle_json: String) -> Result<Arc<Self>, MobileError> {
        let b: BundleJson =
            serde_json::from_str(&bundle_json).map_err(|e| MobileError::Serialization {
                msg: e.to_string(),
            })?;

        let salt_vec = b64_decode(&b.kdf_salt)?;
        let salt: [u8; 16] = salt_vec
            .as_slice()
            .try_into()
            .map_err(|_| MobileError::BadArgument {
                msg: "kdf_salt 长度不对".into(),
            })?;

        let params = KdfParams {
            m_cost: b.kdf_params.m,
            t_cost: b.kdf_params.t,
            p_cost: b.kdf_params.p,
        };

        let mut spaces = Vec::with_capacity(b.spaces.len());
        for s in &b.spaces {
            spaces.push(SpaceEnvelope {
                id: s.id.parse().map_err(|_| MobileError::BadArgument {
                    msg: "空间 id 非法".into(),
                })?,
                name_enc: b64_decode(&s.name_enc)?,
                role: Role::parse(&s.role),
                key_version: s.key_version,
                locked: s.locked,
                enc_space_key: b64_decode(&s.enc_space_key)?,
            });
        }

        let bundle = UnlockBundle {
            user_id: b.user_id,
            kdf_salt: salt,
            kdf_params: params,
            enc_private_key: b64_decode(&b.enc_private_key)?,
            spaces,
        };

        let session = Session::unlock(&password, bundle).map_err(err)?;

        Ok(Arc::new(Self {
            session: Mutex::new(session),
            identity: Mutex::new((String::new(), String::new())),
        }))
    }

    /// 设置展示用的用户信息（登录响应里的 email 与姓名）。
    pub fn set_identity(&self, email: String, display_name: String) {
        if let Ok(mut id) = self.identity.lock() {
            *id = (email, display_name);
        }
    }

    /// 合并同步数据（服务端 `/sync/changes` 原始 JSON）。
    pub fn apply_sync(&self, batch_json: String) -> Result<(), MobileError> {
        let batch: SyncBatch =
            serde_json::from_str(&batch_json).map_err(|e| MobileError::Serialization {
                msg: e.to_string(),
            })?;
        let mut s = self.session.lock().map_err(|_| MobileError::Locked)?;
        s.apply_sync(batch).map_err(err)
    }

    pub fn last_seq(&self) -> i64 {
        self.session.lock().map(|s| s.last_seq()).unwrap_or(0)
    }

    pub fn item_count(&self) -> u32 {
        self.session
            .lock()
            .map(|s| s.items().len() as u32)
            .unwrap_or(0)
    }

    /// 会话信息（空间列表等），JSON。
    pub fn session_info(&self) -> Result<String, MobileError> {
        let (email, name) = self
            .identity
            .lock()
            .map(|id| id.clone())
            .unwrap_or_default();
        let s = self.session.lock().map_err(|_| MobileError::Locked)?;
        let info = view::session_info(&s, &email, &name);
        serde_json::to_string(&info).map_err(|e| MobileError::Serialization {
            msg: e.to_string(),
        })
    }

    /// 搜索，返回 JSON 数组。
    pub fn search(&self, query: String, space_id: Option<String>) -> Result<String, MobileError> {
        let s = self.session.lock().map_err(|_| MobileError::Locked)?;

        let filtered: Vec<pm_core::Item> = match space_id.as_deref() {
            Some(sid) if !sid.is_empty() => {
                let target: Uuid = sid.parse().map_err(|_| MobileError::BadArgument {
                    msg: "空间 id 非法".into(),
                })?;
                s.items()
                    .iter()
                    .filter(|i| i.space_id == target)
                    .cloned()
                    .collect()
            }
            _ => s.items().to_vec(),
        };

        let views: Vec<view::ItemView> = if query.trim().is_empty() {
            filtered.iter().map(|i| view::item_view(&s, i)).collect()
        } else {
            let index = pm_core::SearchIndex::build(&filtered);
            index
                .search(&query)
                .iter()
                .map(|h| view::item_view(&s, &filtered[h.item_pos]))
                .collect()
        };

        serde_json::to_string(&views).map_err(|e| MobileError::Serialization {
            msg: e.to_string(),
        })
    }

    /// 卡片详情，JSON；不存在返回空串。
    pub fn detail(&self, id: String) -> Result<String, MobileError> {
        let s = self.session.lock().map_err(|_| MobileError::Locked)?;
        let target: Uuid = id.parse().map_err(|_| MobileError::BadArgument {
            msg: "卡片 id 非法".into(),
        })?;

        match s.items().iter().find(|i| i.id == target) {
            Some(item) => {
                let d = view::item_detail(&s, item);
                serde_json::to_string(&d).map_err(|e| MobileError::Serialization {
                    msg: e.to_string(),
                })
            }
            None => Ok(String::new()),
        }
    }

    /// 取某个字段的明文。Kotlin 侧每次调用都应触发一次审计上报。
    pub fn reveal(
        &self,
        id: String,
        section_idx: u32,
        field_idx: u32,
    ) -> Result<String, MobileError> {
        let s = self.session.lock().map_err(|_| MobileError::Locked)?;
        let target: Uuid = id.parse().map_err(|_| MobileError::BadArgument {
            msg: "卡片 id 非法".into(),
        })?;
        let item = s
            .items()
            .iter()
            .find(|i| i.id == target)
            .ok_or(MobileError::BadArgument {
                msg: "卡片不存在".into(),
            })?;

        let parsed = item.parsed();
        let (_, refs) = view::build_sections(&parsed);

        refs.get(section_idx as usize)
            .and_then(|x| x.get(field_idx as usize))
            .map(|f| f.value.clone())
            .ok_or(MobileError::BadArgument {
                msg: "字段不存在".into(),
            })
    }

    /// 加密一张卡片，返回 base64url 密文。
    pub fn encrypt_item(
        &self,
        space_id: String,
        item_id: String,
        title: String,
        raw_text: String,
    ) -> Result<String, MobileError> {
        let s = self.session.lock().map_err(|_| MobileError::Locked)?;
        let sid: Uuid = space_id.parse().map_err(|_| MobileError::BadArgument {
            msg: "空间 id 非法".into(),
        })?;
        let iid: Uuid = item_id.parse().map_err(|_| MobileError::BadArgument {
            msg: "卡片 id 非法".into(),
        })?;

        let plain = ItemPlain::new(title, raw_text);
        let blob = s.encrypt_item(sid, iid, &plain).map_err(err)?;
        Ok(b64_encode(&blob))
    }

    /// 空间当前密钥版本。
    pub fn space_key_version(&self, space_id: String) -> Result<u32, MobileError> {
        let s = self.session.lock().map_err(|_| MobileError::Locked)?;
        let sid: Uuid = space_id.parse().map_err(|_| MobileError::BadArgument {
            msg: "空间 id 非法".into(),
        })?;
        let kv = s.spaces().find(|x| x.id == sid).map(|x| x.key_version);
        kv.ok_or(MobileError::BadArgument {
            msg: "空间不存在".into(),
        })
    }
}

// ---------------------------------------------------------------------------
// 顶层工具函数
// ---------------------------------------------------------------------------

/// 从主密码派生 auth_key（登录前用），返回 base64url。
///
/// 安卓上 Argon2id 64 MiB / 3 轮约 1~3 秒，必须在后台线程调用。
#[uniffi::export]
pub fn derive_auth_key(
    password: String,
    salt_b64: String,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<String, MobileError> {
    let salt_vec = b64_decode(&salt_b64)?;
    let salt: [u8; 16] = salt_vec
        .as_slice()
        .try_into()
        .map_err(|_| MobileError::BadArgument {
            msg: "kdf_salt 长度不对".into(),
        })?;

    let params = KdfParams {
        m_cost,
        t_cost,
        p_cost,
    };

    let mk = pm_crypto::kdf::derive_master_key(password.as_bytes(), &salt, params).map_err(err)?;
    let auth_key = pm_crypto::kdf::derive_auth_key(&mk).map_err(err)?;
    Ok(b64_encode(&auth_key))
}

/// 本地解析预览（无需网络、无需解锁），返回 JSON 分组数组。
#[uniffi::export]
pub fn parse_preview(raw: String, title: String) -> Result<String, MobileError> {
    let mut parsed = pm_core::parse(&raw);
    if !title.trim().is_empty() {
        parsed.title = Some(title);
    }
    let (sections, _) = view::build_sections(&parsed);
    serde_json::to_string(&sections).map_err(|e| MobileError::Serialization {
        msg: e.to_string(),
    })
}

/// 生成创建空间所需的密文材料，返回 JSON。
#[uniffi::export]
pub fn prepare_space(vault: Arc<MobileVault>, space_id: String, name: String) -> Result<String, MobileError> {
    let s = vault.session.lock().map_err(|_| MobileError::Locked)?;
    let sid: Uuid = space_id.parse().map_err(|_| MobileError::BadArgument {
        msg: "空间 id 非法".into(),
    })?;

    let space_key: [u8; 32] = pm_crypto::random_bytes();

    let name_enc = pm_crypto::aead::seal(
        &space_key,
        &pm_crypto::aad::space(&sid.to_string()),
        name.as_bytes(),
    )
    .map_err(err)?;

    let enc_space_key = pm_crypto::wrap::wrap_space_key(
        &s.public_key(),
        &space_key,
        &pm_crypto::aad::wrap(&sid.to_string(), s.user_id(), 1),
    )
    .map_err(err)?;

    let out = serde_json::json!({
        "id": sid.to_string(),
        "name_enc": b64_encode(&name_enc),
        "key_version": 1,
        "enc_space_key": b64_encode(&enc_space_key),
    });

    serde_json::to_string(&out).map_err(|e| MobileError::Serialization {
        msg: e.to_string(),
    })
}
