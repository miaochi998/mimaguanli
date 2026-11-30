//! 密钥派生：Argon2id（主密钥）+ HKDF-SHA256（用途子密钥）。
//!
//! # 参数是契约
//!
//! 这里的每一个参数都已写进 `docs/03-安全与密钥体系.md` §3。**改动任何一个
//! 都会让所有已加密数据永久无法解开**，必须同步升级版本号与迁移逻辑。

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize;

use crate::error::{CryptoError, Result};

/// KDF 盐长度（字节）。公开，可存服务器。
pub const SALT_LEN: usize = 16;

/// 所有派生密钥的长度（字节）。
pub const KEY_LEN: usize = 32;

// ---------------------------------------------------------------------------
// HKDF info 标签（用途隔离）
//
// 同一个主密钥派生出多种子密钥。为它们加上不同的 info，即使其中一处的
// 输出泄露，也无法推导出另一处。**这些字符串一旦上线不得修改。**
// ---------------------------------------------------------------------------

/// 认证用：发往服务器做二次哈希，用于登录校验。
pub const INFO_AUTH: &[u8] = b"pm/auth/v1";
/// 加密用：用于解开服务器上存的加密私钥。**永不上传。**
pub const INFO_ENC: &[u8] = b"pm/enc/v1";
/// 本地缓存加密用。
pub const INFO_CACHE: &[u8] = b"pm/cache/v1";
/// 恢复码 → 恢复密钥。
pub const INFO_RECOVERY: &[u8] = b"pm/recovery/v1";
/// 恢复密钥 → 身份证明（发往服务器，服务端二次哈希后存）。
pub const INFO_RECOVERY_PROOF: &[u8] = b"pm/recovery-proof/v1";
/// ECDH 共享密钥 → 空间密钥封装用的 KEK。见 `wrap.rs`。
pub const INFO_SPACEKEY_KEK: &[u8] = b"pm/spacekey/v1";

/// Argon2id 参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KdfParams {
    /// 内存开销，单位 KiB。
    #[serde(rename = "m")]
    pub m_cost: u32,
    /// 迭代次数。
    #[serde(rename = "t")]
    pub t_cost: u32,
    /// 并行度。
    #[serde(rename = "p")]
    pub p_cost: u32,
}

impl KdfParams {
    /// 项目默认参数：64 MiB / 3 轮 / 1 路。
    ///
    /// 这个强度在普通笔记本上约 100~250ms，足以把离线爆破的单次成本抬高
    /// 三到四个数量级，同时又不至于让用户每次解锁都等太久。
    pub const DEFAULT: Self = Self {
        m_cost: 65_536,
        t_cost: 3,
        p_cost: 1,
    };

    /// 参数合法性自检。不是安全校验，只是避免 Argon2 内部报出无法理解的错误。
    pub fn validate(&self) -> Result<()> {
        if self.m_cost < 8 * 1024 {
            return Err(CryptoError::InvalidKdfParams(
                "内存开销不得低于 8 MiB".into(),
            ));
        }
        if self.t_cost < 1 {
            return Err(CryptoError::InvalidKdfParams("迭代次数不得为 0".into()));
        }
        if self.p_cost < 1 {
            return Err(CryptoError::InvalidKdfParams("并行度不得为 0".into()));
        }
        Ok(())
    }
}

impl Default for KdfParams {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// 从主密码派生主密钥（MK）。
///
/// # 安全要点
/// - `salt` 必须每个用户唯一且随机，否则两名相同密码的用户会得到相同 MK。
/// - 返回值在调用方用完后应 `zeroize`。
pub fn derive_master_key(
    password: &[u8],
    salt: &[u8; SALT_LEN],
    params: KdfParams,
) -> Result<[u8; KEY_LEN]> {
    params.validate()?;

    let argon_params = Params::new(params.m_cost, params.t_cost, params.p_cost, Some(KEY_LEN))
        .map_err(|e| CryptoError::InvalidKdfParams(e.to_string()))?;

    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);

    let mut out = [0u8; KEY_LEN];
    argon
        .hash_password_into(password, salt, &mut out)
        .map_err(|_| CryptoError::KdfFailed)?;

    Ok(out)
}

/// 通用 HKDF 派生。盐为空（等价于 HashLen 个零字节，符合 HKDF 规范）。
fn hkdf_derive(ikm: &[u8], info: &[u8]) -> Result<[u8; KEY_LEN]> {
    let hk = Hkdf::<Sha256>::new(None, ikm);
    let mut out = [0u8; KEY_LEN];
    hk.expand(info, &mut out)
        .map_err(|_| CryptoError::HkdfFailed)?;
    Ok(out)
}

/// MK → auth_key（可上传，服务器会再做一次 Argon2id 后存储）。
pub fn derive_auth_key(master_key: &[u8; KEY_LEN]) -> Result<[u8; KEY_LEN]> {
    hkdf_derive(master_key, INFO_AUTH)
}

/// MK → enc_key（**永不上传**，用于解开服务器上的加密私钥）。
pub fn derive_enc_key(master_key: &[u8; KEY_LEN]) -> Result<[u8; KEY_LEN]> {
    hkdf_derive(master_key, INFO_ENC)
}

/// MK → cache_key（本地缓存文件加密）。
pub fn derive_cache_key(master_key: &[u8; KEY_LEN]) -> Result<[u8; KEY_LEN]> {
    hkdf_derive(master_key, INFO_CACHE)
}

/// 恢复码 → recovery_key。
///
/// 恢复码是用户注册时生成、离线保存的 32 字节随机值（Base32 展示）。
pub fn derive_recovery_key(code: &[u8; KEY_LEN]) -> Result<[u8; KEY_LEN]> {
    hkdf_derive(code, INFO_RECOVERY)
}

/// recovery_key → recovery_proof（发往服务器，用于证明「我持有恢复码」）。
pub fn derive_recovery_proof(recovery_key: &[u8; KEY_LEN]) -> Result<[u8; KEY_LEN]> {
    hkdf_derive(recovery_key, INFO_RECOVERY_PROOF)
}

/// ECDH 共享密钥 + 双方公钥 → 封装用 KEK。
///
/// `salt` 绑定 `eph_pk || recipient_pk`，保证同一个共享密钥在不同收件人、
/// 不同临时密钥组合下派生出的 KEK 互不相同。
pub fn derive_spacekey_kek(
    shared: &[u8; KEY_LEN],
    eph_pk: &[u8; KEY_LEN],
    recipient_pk: &[u8; KEY_LEN],
) -> Result<[u8; KEY_LEN]> {
    let mut salt = [0u8; KEY_LEN * 2];
    salt[..KEY_LEN].copy_from_slice(eph_pk);
    salt[KEY_LEN..].copy_from_slice(recipient_pk);

    let hk = Hkdf::<Sha256>::new(Some(&salt), shared);
    let mut out = [0u8; KEY_LEN];
    hk.expand(INFO_SPACEKEY_KEK, &mut out)
        .map_err(|_| CryptoError::HkdfFailed)?;

    salt.zeroize();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn salt(v: u8) -> [u8; SALT_LEN] {
        [v; SALT_LEN]
    }

    #[test]
    fn 主密钥对密码与盐敏感() {
        let p = KdfParams {
            m_cost: 8 * 1024,
            t_cost: 1,
            p_cost: 1,
        };
        let a = derive_master_key(b"correct horse battery staple", &salt(1), p).unwrap();
        let b = derive_master_key(b"correct horse battery staple", &salt(2), p).unwrap();
        let c = derive_master_key(b"correct horse battery stapl3", &salt(1), p).unwrap();

        assert_ne!(a, b, "盐变了 MK 必须变");
        assert_ne!(a, c, "密码变了 MK 必须变");
    }

    #[test]
    fn 派生是确定性的() {
        let p = KdfParams {
            m_cost: 8 * 1024,
            t_cost: 1,
            p_cost: 1,
        };
        let a = derive_master_key(b"pw", &salt(1), p).unwrap();
        let b = derive_master_key(b"pw", &salt(1), p).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn 不同用途派生出不同子密钥() {
        let mk = [7u8; KEY_LEN];
        let auth = derive_auth_key(&mk).unwrap();
        let enc = derive_enc_key(&mk).unwrap();
        let cache = derive_cache_key(&mk).unwrap();

        assert_ne!(auth, enc);
        assert_ne!(auth, cache);
        assert_ne!(enc, cache);
        // enc_key 绝不应等于 MK 本身
        assert_ne!(enc, mk);
    }

    #[test]
    fn 非法参数被拒绝() {
        let bad = KdfParams {
            m_cost: 1024, // 低于 8 MiB
            t_cost: 1,
            p_cost: 1,
        };
        assert!(matches!(
            derive_master_key(b"pw", &salt(1), bad),
            Err(CryptoError::InvalidKdfParams(_))
        ));
    }
}
