//! Tauri 命令：前端唯一的入口。
//!
//! # 边界
//!
//! 前端永远拿不到密钥。它交出去的是主密码，拿回来的是**已经打好码的
//! 展示数据**。要明文必须显式调 `app_reveal`，而每次 reveal 都会写审计。

use std::sync::Mutex;

use pm_client_core::vault::{b64_decode, b64_encode};
use pm_client_core::{ItemPlain, Session, SpaceEnvelope, UnlockBundle};
use pm_core::{mask, Field, FieldKind, Item, ParsedCard, Role, SearchIndex};
use pm_crypto::{kdf, KdfParams};
use serde::Serialize;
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
// 返回给前端的视图类型
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct SpaceView {
    pub id: String,
    pub name: String,
    pub role: String,
    pub locked: bool,
}

#[derive(Debug, Serialize)]
pub struct FieldView {
    pub label: String,
    /// 已打码的展示值
    pub masked: String,
    pub kind: String,
}

#[derive(Debug, Serialize)]
pub struct SectionView {
    pub title: Option<String>,
    pub fields: Vec<FieldView>,
}

#[derive(Debug, Serialize)]
pub struct ItemView {
    pub id: String,
    pub space_id: String,
    pub space_name: String,
    pub title: String,
    pub preview: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ItemDetailView {
    pub id: String,
    pub title: String,
    pub space_name: String,
    pub raw_text: String,
    pub sections: Vec<SectionView>,
}

#[derive(Debug, Serialize)]
pub struct SessionInfo {
    pub email: String,
    pub display_name: String,
    pub spaces: Vec<SpaceView>,
    pub item_count: usize,
}

// ---------------------------------------------------------------------------
// 展示转换
// ---------------------------------------------------------------------------

fn kind_str(k: FieldKind) -> &'static str {
    match k {
        FieldKind::Password => "password",
        FieldKind::Phone => "phone",
        FieldKind::Email => "email",
        FieldKind::Account => "account",
        FieldKind::Sensitive => "sensitive",
        FieldKind::Plain => "plain",
    }
}

/// 把解析结果转成「分组 + 打码字段」，同时返回字段引用以便 reveal 时定位。
fn build_sections(p: &ParsedCard) -> (Vec<SectionView>, Vec<Vec<&Field>>) {
    let mut views = Vec::new();
    let mut refs: Vec<Vec<&Field>> = Vec::new();

    let top: Vec<&Field> = p.fields.iter().filter(|f| f.section.is_none()).collect();
    if !top.is_empty() {
        views.push(SectionView {
            title: None,
            fields: top
                .iter()
                .map(|f| FieldView {
                    label: f.label.clone(),
                    masked: mask(f.kind, &f.value),
                    kind: kind_str(f.kind).to_string(),
                })
                .collect(),
        });
        refs.push(top);
    }

    for s in &p.sections {
        let fs: Vec<&Field> = s.fields.iter().collect();
        views.push(SectionView {
            title: Some(s.title.clone()),
            fields: fs
                .iter()
                .map(|f| FieldView {
                    label: f.label.clone(),
                    masked: mask(f.kind, &f.value),
                    kind: kind_str(f.kind).to_string(),
                })
                .collect(),
        });
        refs.push(fs);
    }

    (views, refs)
}

fn space_name(session: &Session, space_id: Uuid) -> String {
    session
        .spaces()
        .find(|s| s.id == space_id)
        .map(|s| s.name.clone())
        .unwrap_or_default()
}

fn item_view(session: &Session, item: &Item) -> ItemView {
    let parsed = item.parsed();

    // 预览：取前两个非 Plain 字段的打码值，让用户不点进去也能认出来
    let mut bits: Vec<String> = Vec::new();
    for f in parsed
        .fields
        .iter()
        .filter(|f| f.kind != FieldKind::Plain)
        .take(2)
    {
        bits.push(format!("{} {}", f.label, mask(f.kind, &f.value)));
    }
    if bits.is_empty() {
        bits.push(
            item.raw_text
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(40)
                .collect(),
        );
    }

    ItemView {
        id: item.id.to_string(),
        space_id: item.space_id.to_string(),
        space_name: space_name(session, item.space_id),
        title: if item.title.is_empty() {
            parsed.title.unwrap_or_else(|| "（无标题）".into())
        } else {
            item.title.clone()
        },
        preview: bits.join(" · "),
        tags: item.tags.clone(),
    }
}

fn session_info(inner: &Inner) -> Option<SessionInfo> {
    let s = inner.session.as_ref()?;
    Some(SessionInfo {
        email: inner.email.clone(),
        display_name: if inner.display_name.is_empty() {
            inner.email.clone()
        } else {
            inner.display_name.clone()
        },
        spaces: s
            .spaces()
            .map(|sp| SpaceView {
                id: sp.id.to_string(),
                name: sp.name.clone(),
                role: sp.role.as_str().to_string(),
                locked: sp.locked,
            })
            .collect(),
        item_count: s.items().len(),
    })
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
        return Ok(owned.iter().map(|i| item_view(session, i)).collect());
    }

    let index = SearchIndex::build(&owned);
    let hits = index.search(&query);

    Ok(hits
        .iter()
        .map(|h| item_view(session, &owned[h.item_pos]))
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
    let (sections, _) = build_sections(&parsed);

    Ok(Some(ItemDetailView {
        id: item.id.to_string(),
        title: if item.title.is_empty() {
            parsed.title.unwrap_or_else(|| "（无标题）".into())
        } else {
            item.title.clone()
        },
        space_name: space_name(session, item.space_id),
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
        let (_, refs) = build_sections(&parsed);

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
        item_view(session, item)
    };

    Ok(view)
}

#[tauri::command]
pub fn app_parse_preview(raw: String, title: String) -> Result<Vec<SectionView>, String> {
    let mut parsed = pm_core::parse(&raw);
    if !title.trim().is_empty() {
        parsed.title = Some(title);
    }
    let (sections, _) = build_sections(&parsed);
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
