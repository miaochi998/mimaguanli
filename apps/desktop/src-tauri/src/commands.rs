//! Tauri 命令：前端唯一的入口。
//!
//! # 边界
//!
//! 前端永远拿不到密钥。它交出去的是主密码，拿回来的是**已经打好码的
//! 展示数据**。要明文必须显式调 `app_reveal`，而每次 reveal 都会写审计。

use std::sync::Mutex;

use pm_client_core::vault::{b64_decode, b64_encode};
use pm_client_core::{ItemPlain, Session, SpaceEnvelope, UnlockBundle};
use pm_core::{Item, Role, SearchIndex};
use pm_crypto::{kdf, KdfParams};
use tauri::State;
use uuid::Uuid;

use crate::client::Api;

pub struct AppState {
    pub inner: Mutex<Inner>,
}

#[derive(Default)]
pub struct Inner {
    pub server: String,
    pub email: String,
    pub display_name: String,
    pub session: Option<Session>,
    pub api: Option<Api>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }
}

// ---------------------------------------------------------------------------
// 视图与展示转换来自 pm-client-core::view —— 桌面端与 Web 端共用同一套打码规则
// ---------------------------------------------------------------------------

pub use pm_client_core::view::{ItemDetailView, ItemView, SectionView, SessionInfo, SpaceView};

/// 从内部状态构造会话信息（内部辅助，不是命令）。
fn session_info(inner: &Inner) -> Option<SessionInfo> {
    let session = inner.session.as_ref()?;
    Some(pm_client_core::view::session_info(
        session,
        &inner.email,
        &inner.display_name,
    ))
}

// ---------------------------------------------------------------------------
// 命令
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn app_prelogin(
    _state: State<'_, AppState>,
    server: String,
    email: String,
) -> Result<serde_json::Value, String> {
    let api = Api::new(&server);
    let p = api.prelogin(&email).await?;
    Ok(serde_json::json!({
        "kdf_salt": p.kdf_salt,
        "kdf_params": p.kdf_params,
        "totp_required": p.totp_required,
    }))
}

#[tauri::command]
pub async fn app_login(
    state: State<'_, AppState>,
    server: String,
    email: String,
    password: String,
) -> Result<SessionInfo, String> {
    let base = Api::new(&server);

    // 1. 拿 KDF 参数
    let pre = base.prelogin(&email).await?;

    let salt_vec = b64_decode(&pre.kdf_salt).map_err(|e| e.to_string())?;
    let salt: [u8; 16] = salt_vec
        .as_slice()
        .try_into()
        .map_err(|_| "服务端返回的 kdf_salt 长度不对".to_string())?;

    let params = KdfParams {
        m_cost: pre.kdf_params["m"].as_u64().unwrap_or(65536) as u32,
        t_cost: pre.kdf_params["t"].as_u64().unwrap_or(3) as u32,
        p_cost: pre.kdf_params["p"].as_u64().unwrap_or(1) as u32,
    };

    // 2. 本地派生 auth_key（主密码不离开这台电脑）
    let mk = kdf::derive_master_key(password.as_bytes(), &salt, params)
        .map_err(|e| format!("派生主密钥失败：{e}"))?;
    let auth_key = kdf::derive_auth_key(&mk).map_err(|e| format!("派生认证密钥失败：{e}"))?;
    let auth_key_b64 = b64_encode(&auth_key);

    // 3. 登录
    let login = base.login(&email, &auth_key_b64).await?;

    // 4. 构造解锁材料
    let mut envelopes = Vec::with_capacity(login.spaces.len());
    for s in &login.spaces {
        envelopes.push(SpaceEnvelope {
            id: s.id.parse().map_err(|_| "空间 id 非法".to_string())?,
            name_enc: b64_decode(&s.name_enc).map_err(|e| e.to_string())?,
            role: Role::parse(&s.role),
            key_version: s.key_version as u32,
            locked: s.locked,
            enc_space_key: b64_decode(&s.enc_space_key).map_err(|e| e.to_string())?,
        });
    }

    let bundle = UnlockBundle {
        user_id: login.user.id.clone(),
        kdf_salt: salt,
        kdf_params: params,
        enc_private_key: b64_decode(&login.user.enc_private_key).map_err(|e| e.to_string())?,
        spaces: envelopes,
    };

    let mut session = Session::unlock(&password, bundle).map_err(|e| format!("解锁失败：{e}"))?;

    // 5. 首次全量拉取（每页 200 条，循环直到 has_more = false）
    let api = base.clone().with_token(login.token.clone());
    for _ in 0..200 {
        let batch = api.sync(session.last_seq()).await?;
        let has_more = batch.has_more;
        session
            .apply_sync(batch)
            .map_err(|e| format!("同步合并失败：{e}"))?;
        if !has_more {
            break;
        }
    }

    let info = {
        let mut inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
        inner.server = server;
        inner.email = email;
        inner.display_name = login.user.display_name.clone();
        inner.session = Some(session);
        inner.api = Some(base.clone().with_token(login.token));
        session_info(&inner).ok_or_else(|| "会话初始化失败".to_string())?
    };

    Ok(info)
}

#[tauri::command]
pub fn app_logout(state: State<'_, AppState>) -> Result<(), String> {
    let mut inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
    // drop 时会话内的密钥被 zeroize
    inner.session = None;
    inner.api = None;
    Ok(())
}

#[tauri::command]
pub fn app_session(state: State<'_, AppState>) -> Result<Option<SessionInfo>, String> {
    let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
    Ok(session_info(&inner))
}

#[tauri::command]
pub fn app_search(
    state: State<'_, AppState>,
    query: String,
    space_id: Option<String>,
) -> Result<Vec<ItemView>, String> {
    let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
    let session = inner.session.as_ref().ok_or("未登录")?;

    let filtered: Vec<&Item> = match &space_id {
        Some(sid) if !sid.is_empty() => {
            let target: Uuid = sid.parse().map_err(|_| "空间 id 非法".to_string())?;
            session
                .items()
                .iter()
                .filter(|i| i.space_id == target)
                .collect()
        }
        _ => session.items().iter().collect(),
    };

    let owned: Vec<Item> = filtered.into_iter().cloned().collect();

    if query.trim().is_empty() {
        return Ok(owned
            .iter()
            .map(|i| pm_client_core::view::item_view(session, i))
            .collect());
    }

    let index = SearchIndex::build(&owned);
    let hits = index.search(&query);

    Ok(hits
        .iter()
        .map(|h| pm_client_core::view::item_view(session, &owned[h.item_pos]))
        .collect())
}

#[tauri::command]
pub fn app_item_detail(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<ItemDetailView>, String> {
    let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
    let session = inner.session.as_ref().ok_or("未登录")?;

    let target: Uuid = id.parse().map_err(|_| "卡片 id 非法".to_string())?;
    let Some(item) = session.items().iter().find(|i| i.id == target) else {
        return Ok(None);
    };

    let parsed = item.parsed();
    let (sections, _) = pm_client_core::view::build_sections(&parsed);

    Ok(Some(ItemDetailView {
        id: item.id.to_string(),
        title: if item.title.is_empty() {
            parsed.title.unwrap_or_else(|| "（无标题）".into())
        } else {
            item.title.clone()
        },
        space_name: pm_client_core::view::space_name(session, item.space_id),
        raw_text: item.raw_text.clone(),
        sections,
    }))
}

#[tauri::command]
pub async fn app_reveal(
    state: State<'_, AppState>,
    item_id: String,
    section_idx: usize,
    field_idx: usize,
) -> Result<String, String> {
    // 先在锁内取出明文与审计要素，再释放锁做网络上报
    let (plain, space_id, item_uuid, api) = {
        let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
        let session = inner.session.as_ref().ok_or("未登录")?;

        let target: Uuid = item_id.parse().map_err(|_| "卡片 id 非法".to_string())?;
        let item = session
            .items()
            .iter()
            .find(|i| i.id == target)
            .ok_or("卡片不存在")?;

        let parsed = item.parsed();
        let (_, refs) = pm_client_core::view::build_sections(&parsed);

        let field = refs
            .get(section_idx)
            .and_then(|s| s.get(field_idx))
            .ok_or("字段不存在")?;

        (
            field.value.clone(),
            item.space_id.to_string(),
            target,
            inner.api.clone(),
        )
    };

    // 审计上报：失败不影响用户看密码，但要留日志
    if let Some(api) = api {
        if let Err(e) = api.report_view(&space_id, &item_uuid.to_string()).await {
            eprintln!("审计上报失败：{e}");
        }
    }

    Ok(plain)
}

#[tauri::command]
pub async fn app_create_space(
    state: State<'_, AppState>,
    name: String,
) -> Result<SpaceView, String> {
    if name.trim().is_empty() {
        return Err("空间名不能为空".into());
    }

    let space_id = Uuid::new_v4();

    // 锁内：生成空间密钥、加密空间名、用自己公钥封装
    let (name_enc_b64, enc_space_key_b64, api) = {
        let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
        let session = inner.session.as_ref().ok_or("未登录")?;

        let space_key: [u8; 32] = pm_crypto::random_bytes();

        let name_enc = pm_crypto::aead::seal(
            &space_key,
            &pm_crypto::aad::space(&space_id.to_string()),
            name.as_bytes(),
        )
        .map_err(|e| format!("加密空间名失败：{e}"))?;

        let enc_space_key = pm_crypto::wrap::wrap_space_key(
            &session.public_key(),
            &space_key,
            &pm_crypto::aad::wrap(&space_id.to_string(), session.user_id(), 1),
        )
        .map_err(|e| format!("封装空间密钥失败：{e}"))?;

        (
            pm_client_core::vault::b64_encode(&name_enc),
            pm_client_core::vault::b64_encode(&enc_space_key),
            inner.api.clone(),
        )
    };

    let api = api.ok_or("未连接服务器")?;
    api.create_space(&space_id.to_string(), &name_enc_b64, 1, &enc_space_key_b64)
        .await?;

    // 重新同步：这样 Session 才能解出自己刚建的空间密钥
    let since = {
        let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
        inner.session.as_ref().ok_or("未登录")?.last_seq()
    };
    let batch = api.sync(since).await?;
    {
        let mut inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
        let session = inner.session.as_mut().ok_or("未登录")?;
        session
            .apply_sync(batch)
            .map_err(|e| format!("同步合并失败：{e}"))?;
    }

    let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
    let session = inner.session.as_ref().ok_or("未登录")?;
    let sp = session
        .spaces()
        .find(|s| s.id == space_id)
        .ok_or("空间创建后未能加载，请重试")?;

    Ok(SpaceView {
        id: sp.id.to_string(),
        name: sp.name.clone(),
        role: sp.role.as_str().to_string(),
        locked: sp.locked,
    })
}

#[tauri::command]
pub async fn app_create_item(
    state: State<'_, AppState>,
    space_id: String,
    title: String,
    raw_text: String,
) -> Result<ItemView, String> {
    if raw_text.trim().is_empty() {
        return Err("内容为空".into());
    }

    let target: Uuid = space_id.parse().map_err(|_| "空间 id 非法".to_string())?;
    let item_id = Uuid::new_v4();

    // 锁内加密
    let (blob_b64, key_version, api) = {
        let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
        let session = inner.session.as_ref().ok_or("未登录")?;

        let plain = ItemPlain::new(title.clone(), raw_text.clone());
        let blob = session
            .encrypt_item(target, item_id, &plain)
            .map_err(|e| format!("加密失败：{e}"))?;

        let kv = session
            .spaces()
            .find(|s| s.id == target)
            .map(|s| s.key_version)
            .ok_or("空间不存在")?;

        (b64_encode(&blob), kv, inner.api.clone())
    };

    let api = api.ok_or("未连接服务器")?;
    let resp = api
        .create_item(&space_id, &item_id.to_string(), &blob_b64, key_version)
        .await?;

    // 锁内更新本地
    let view = {
        let mut inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;

        {
            let session = inner.session.as_mut().ok_or("未登录")?;
            session.upsert_item(Item {
                id: item_id,
                space_id: target,
                title,
                raw_text,
                tags: Vec::new(),
                seq: resp.seq,
            });
        }

        let session = inner.session.as_ref().ok_or("未登录")?;
        let item = session
            .items()
            .iter()
            .find(|i| i.id == item_id)
            .ok_or("刚创建的卡片不见了")?;
        pm_client_core::view::item_view(session, item)
    };

    Ok(view)
}

#[tauri::command]
pub fn app_parse_preview(raw: String, title: String) -> Result<Vec<SectionView>, String> {
    let mut parsed = pm_core::parse(&raw);
    if !title.trim().is_empty() {
        parsed.title = Some(title);
    }
    let (sections, _) = pm_client_core::view::build_sections(&parsed);
    Ok(sections)
}

#[tauri::command]
pub async fn app_sync(state: State<'_, AppState>) -> Result<i64, String> {
    let (since, api) = {
        let inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
        let session = inner.session.as_ref().ok_or("未登录")?;
        (session.last_seq(), inner.api.clone().ok_or("未连接服务器")?)
    };

    let batch = api.sync(since).await?;
    let next = batch.next_seq;

    let mut inner = state.inner.lock().map_err(|_| "状态锁中毒".to_string())?;
    if let Some(session) = inner.session.as_mut() {
        session
            .apply_sync(batch)
            .map_err(|e| format!("同步合并失败：{e}"))?;
    }

    Ok(next)
}
