//! 解锁会话：持有密钥、解密卡片、合并同步结果。
//!
//! # 密钥生命周期
//!
//! 所有密钥都包在 `Zeroizing` 里：`Session` 被 drop 时（锁屏、退出、切换用户）
//! 自动清零。**没有任何密钥会被写进缓存文件**——`space_key` 每次解锁都要
//! 重新从服务器上的封装里解出来。

use std::collections::HashMap;

use pm_core::{Item, Role, Space};
use pm_crypto::{aad, aead, kdf, wrap, KeyPair};
use serde::Deserialize;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::wire::{decode_plain, encode_plain, ItemPlain};
use crate::{ClientError, Result};

/// 解锁所需的全部外部材料（来自登录响应）。
pub struct UnlockBundle {
    pub user_id: String,
    pub kdf_salt: [u8; 16],
    pub kdf_params: kdf::KdfParams,
    /// 服务器上存的「用 enc_key 加密的私钥」。
    pub enc_private_key: Vec<u8>,
    pub spaces: Vec<SpaceEnvelope>,
}

/// 一个空间的密钥封装。
pub struct SpaceEnvelope {
    pub id: Uuid,
    pub name_enc: Vec<u8>,
    pub role: Role,
    pub key_version: u32,
    pub locked: bool,
    pub enc_space_key: Vec<u8>,
}

struct SpaceCtx {
    space: Space,
    key: Zeroizing<[u8; 32]>,
}

/// 解锁后的会话。
pub struct Session {
    user_id: String,
    spaces: HashMap<Uuid, SpaceCtx>,
    items: Vec<Item>,
    last_seq: i64,
    /// 保留 `enc_key` 是为了改主密码时重加密私钥（P1）。
    #[allow(dead_code)]
    enc_key: Zeroizing<[u8; 32]>,
    cache_key: Zeroizing<[u8; 32]>,
    keypair: KeyPair,
}

impl Session {
    /// 用主密码解锁。
    ///
    /// 会执行一次 Argon2id（64 MiB / 3 轮）。如果调用方已经算过一次
    /// （例如登录前为了拿 auth_key），应改用 [`Session::unlock_with_keys`]，
    /// 否则浏览器端会白等 1~2 秒。
    pub fn unlock(password: &str, bundle: UnlockBundle) -> Result<Self> {
        let mk = kdf::derive_master_key(password.as_bytes(), &bundle.kdf_salt, bundle.kdf_params)?;
        let mk = Zeroizing::new(mk);
        let enc_key = kdf::derive_enc_key(&mk)?;
        let cache_key = kdf::derive_cache_key(&mk)?;
        Self::unlock_with_keys(enc_key, cache_key, bundle)
    }

    /// 用已经派生好的 `enc_key` / `cache_key` 解锁。
    ///
    /// 调用方必须保证这两个密钥确实来自同一个主密码 —— 这是 Web 端为了
    /// 避免重复计算 Argon2id 而使用的路径。
    pub fn unlock_with_keys(
        enc_key: [u8; 32],
        cache_key: [u8; 32],
        bundle: UnlockBundle,
    ) -> Result<Self> {
        let enc_key = Zeroizing::new(enc_key);
        let cache_key = Zeroizing::new(cache_key);

        // 解出私钥
        let sk_bytes = aead::open(&enc_key, aad::privkey(), &bundle.enc_private_key)?;
        let sk_arr: [u8; 32] = sk_bytes
            .as_slice()
            .try_into()
            .map_err(|_| ClientError::BadPrivateKey)?;
        let keypair = KeyPair::from_secret_bytes(sk_arr);

        // 3. 逐个解空间密钥
        let mut spaces = HashMap::new();
        for env in bundle.spaces {
            let key = unwrap_key(&keypair, &bundle.user_id, &env)?;
            spaces.insert(
                env.id,
                SpaceCtx {
                    space: Space {
                        id: env.id,
                        name: decrypt_space_name(&key, &env)?,
                        role: env.role,
                        key_version: env.key_version,
                        locked: env.locked,
                    },
                    key,
                },
            );
        }

        Ok(Self {
            user_id: bundle.user_id,
            spaces,
            items: Vec::new(),
            last_seq: 0,
            enc_key,
            cache_key,
            keypair,
        })
    }

    pub fn last_seq(&self) -> i64 {
        self.last_seq
    }

    pub fn user_id(&self) -> &str {
        &self.user_id
    }

    /// 自己的 X25519 公钥（接收空间密钥封装用）。
    pub fn public_key(&self) -> [u8; 32] {
        self.keypair.public_bytes()
    }

    pub fn spaces(&self) -> impl Iterator<Item = &Space> {
        self.spaces.values().map(|c| &c.space)
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// 解密一张卡片（不含 AAD 校验之外的任何服务端参与）。
    pub fn decrypt_item(
        &self,
        space_id: Uuid,
        item_id: Uuid,
        key_version: u32,
        blob: &[u8],
    ) -> Result<ItemPlain> {
        let ctx = self
            .spaces
            .get(&space_id)
            .ok_or(ClientError::SpaceNotFound)?;
        let aad_bytes = aad::item(&space_id.to_string(), &item_id.to_string(), key_version);
        let plain = aead::open(&ctx.key, &aad_bytes, blob)?;
        decode_plain(&plain)
    }

    /// 加密一张卡片，返回可上传的密文。
    pub fn encrypt_item(
        &self,
        space_id: Uuid,
        item_id: Uuid,
        plain: &ItemPlain,
    ) -> Result<Vec<u8>> {
        let ctx = self
            .spaces
            .get(&space_id)
            .ok_or(ClientError::SpaceNotFound)?;
        let aad_bytes = aad::item(
            &space_id.to_string(),
            &item_id.to_string(),
            ctx.space.key_version,
        );
        let bytes = encode_plain(plain)?;
        Ok(aead::seal(&ctx.key, &aad_bytes, &bytes)?)
    }

    /// 往内存里塞一张已解密的卡片（新建流程用）。
    pub fn upsert_item(&mut self, item: Item) {
        match self.items.iter_mut().find(|i| i.id == item.id) {
            Some(existing) => *existing = item,
            None => self.items.push(item),
        }
    }

    /// 合并一批同步结果。
    ///
    /// 处理顺序很重要：
    /// 1. **成员**（可能带来新的空间密钥，或撤销某个空间）
    /// 2. **空间**（用刚拿到的密钥解 name）
    /// 3. **卡片**（需要空间密钥）
    /// 4. **墓碑**（删除）
    pub fn apply_sync(&mut self, batch: SyncBatch) -> Result<()> {
        // 1. 成员变更
        for m in &batch.members {
            if m.user_id != self.user_id {
                continue;
            }
            let space_id: Uuid = m
                .space_id
                .parse()
                .map_err(|_| ClientError::BadId(m.space_id.clone()))?;

            if m.revoked_at.is_some() {
                // 自己被撤权：立刻丢弃本地该空间的一切明文
                self.spaces.remove(&space_id);
                self.items.retain(|i| i.space_id != space_id);
                continue;
            }

            // 密钥更新（轮换后会变）
            let needs_update = match self.spaces.get(&space_id) {
                Some(ctx) => ctx.space.key_version != m.key_version as u32,
                None => true,
            };

            if needs_update {
                let env = SpaceEnvelope {
                    id: space_id,
                    name_enc: Vec::new(),
                    role: Role::parse(&m.role),
                    key_version: m.key_version as u32,
                    locked: false,
                    enc_space_key: b64_decode(&m.enc_space_key)?,
                };
                let key = unwrap_key(&self.keypair, &self.user_id, &env)?;

                match self.spaces.get_mut(&space_id) {
                    Some(ctx) => {
                        ctx.space.key_version = env.key_version;
                        ctx.space.role = env.role;
                        ctx.key = key;
                    }
                    None => {
                        // 新空间：名字等 spaces 那段解密
                        self.spaces.insert(
                            space_id,
                            SpaceCtx {
                                space: Space {
                                    id: space_id,
                                    name: String::new(),
                                    role: env.role,
                                    key_version: env.key_version,
                                    locked: false,
                                },
                                key,
                            },
                        );
                    }
                }
            }
        }

        // 2. 空间元数据
        for s in &batch.spaces {
            let space_id: Uuid = s.id.parse().map_err(|_| ClientError::BadId(s.id.clone()))?;

            if let Some(ctx) = self.spaces.get_mut(&space_id) {
                if !s.name_enc.is_empty() && s.key_version as u32 == ctx.space.key_version {
                    let aad_bytes = aad::space(&s.id);
                    let enc = b64_decode(&s.name_enc)?;
                    let name = aead::open(&ctx.key, &aad_bytes, &enc)?;
                    ctx.space.name =
                        String::from_utf8(name).map_err(|_| ClientError::BadSpaceName)?;
                }
                ctx.space.locked = s.locked;
            }
        }

        // 3. 卡片
        for it in &batch.items {
            let space_id: Uuid = it
                .space_id
                .parse()
                .map_err(|_| ClientError::BadId(it.space_id.clone()))?;
            let item_id: Uuid = it
                .id
                .parse()
                .map_err(|_| ClientError::BadId(it.id.clone()))?;

            // 没有该空间密钥说明是被撤销/未授权，跳过而不是报错
            if !self.spaces.contains_key(&space_id) {
                continue;
            }

            let blob = b64_decode(&it.blob_enc)?;
            let plain = self.decrypt_item(space_id, item_id, it.key_version as u32, &blob)?;

            self.upsert_item(Item {
                id: item_id,
                space_id,
                title: plain.title,
                raw_text: plain.raw,
                tags: plain.tags,
                seq: it.seq,
            });
        }

        // 4. 墓碑
        for t in &batch.tombstones {
            if let Ok(id) = t.id.parse::<Uuid>() {
                self.items.retain(|i| i.id != id);
            }
        }

        self.last_seq = batch.next_seq;
        Ok(())
    }

    pub fn cache_key(&self) -> &[u8; 32] {
        &self.cache_key
    }

    /// 供缓存使用：把当前可缓存的状态导出（不含任何密钥）。
    pub fn export_cache(&self) -> crate::cache::CacheData {
        crate::cache::CacheData {
            last_seq: self.last_seq,
            spaces: self
                .spaces
                .values()
                .map(|c| crate::cache::CachedSpace {
                    id: c.space.id.to_string(),
                    name: c.space.name.clone(),
                    role: c.space.role.as_str().to_string(),
                    key_version: c.space.key_version,
                    locked: c.space.locked,
                })
                .collect(),
            items: self
                .items
                .iter()
                .map(|i| crate::cache::CachedItem {
                    id: i.id.to_string(),
                    space_id: i.space_id.to_string(),
                    title: i.title.clone(),
                    raw: i.raw_text.clone(),
                    tags: i.tags.clone(),
                    seq: i.seq,
                })
                .collect(),
        }
    }
}

fn unwrap_key(
    keypair: &KeyPair,
    user_id: &str,
    env: &SpaceEnvelope,
) -> Result<Zeroizing<[u8; 32]>> {
    let aad_bytes = aad::wrap(&env.id.to_string(), user_id, env.key_version);
    let key = wrap::unwrap_space_key(keypair, &env.enc_space_key, &aad_bytes)?;
    Ok(Zeroizing::new(key))
}

fn decrypt_space_name(key: &[u8; 32], env: &SpaceEnvelope) -> Result<String> {
    if env.name_enc.is_empty() {
        return Ok(String::new());
    }
    let aad_bytes = aad::space(&env.id.to_string());
    let name = aead::open(key, &aad_bytes, &env.name_enc)?;
    String::from_utf8(name).map_err(|_| ClientError::BadSpaceName)
}

// ---------------------------------------------------------------------------
// 同步响应（与服务端 JSON 对应）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct SyncBatch {
    #[serde(default)]
    pub items: Vec<SyncItem>,
    #[serde(default)]
    pub tombstones: Vec<SyncTombstone>,
    #[serde(default)]
    pub spaces: Vec<SyncSpace>,
    #[serde(default)]
    pub members: Vec<SyncMember>,
    pub next_seq: i64,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SyncItem {
    pub id: String,
    pub space_id: String,
    /// base64url 编码的密文
    pub blob_enc: String,
    pub key_version: i64,
    pub seq: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SyncTombstone {
    pub id: String,
    pub space_id: String,
    pub deleted_seq: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SyncSpace {
    pub id: String,
    /// base64url 编码的密文
    pub name_enc: String,
    pub key_version: i64,
    pub locked: bool,
    pub seq: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SyncMember {
    pub space_id: String,
    pub user_id: String,
    pub role: String,
    /// base64url 编码的封装
    pub enc_space_key: String,
    pub key_version: i64,
    pub revoked_at: Option<String>,
    pub seq: i64,
}

/// base64url 解码。
pub fn b64_decode(s: &str) -> Result<Vec<u8>> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    URL_SAFE_NO_PAD
        .decode(s)
        .map_err(|_| ClientError::BadBase64)
}

/// base64url 编码。
pub fn b64_encode(bytes: &[u8]) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    URL_SAFE_NO_PAD.encode(bytes)
}
