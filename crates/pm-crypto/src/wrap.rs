//! 空间密钥封装（ECIES）。
//!
//! # 要解决的问题
//!
//! 空间密钥 `space_key` 必须送达每一位有权限的成员，但**服务器不能看到它**。
//! 做法：用每位成员的公钥分别加密一次，服务器只存「给谁的密文包裹」。
//!
//! # 结构
//!
//! ```text
//! blob = version(1) || eph_pk(32) || nonce(24) || ciphertext(48)
//!                                              └─ 加密后的 space_key(32) + tag(16)
//! ```
//!
//! # 流程
//!
//! 封装方：
//! ```text
//! eph        = 一次性 X25519 私钥
//! shared     = X25519(eph, pk_recipient)
//! kek        = HKDF(shared, salt = eph_pk || pk_recipient, info = "pm/spacekey/v1")
//! ciphertext = XChaCha20-Poly1305(kek, space_key, aad = "pm/spacekey-aad/v1" || ...)
//! ```
//!
//! 解封装方用 `X25519(sk_recipient, eph_pk)` 得到同一个 `shared`，进而得到同一个 `kek`。
//!
//! # 三个安全细节
//!
//! 1. **一次性临时密钥**：每次授权都换新的 `eph`，不复用。
//! 2. **盐里绑定双方公钥**：同一份 shared 在不同收件人下派生出不同 KEK，
//!    防止把给 A 的包裹换给 B。
//! 3. **AAD 绑定上下文**：`space_id / recipient_id / key_version` 参与认证，
//!    防止把某人在 A 空间的包裹搬到 B 空间，或回滚到旧密钥版本。

use rand_core::{OsRng, RngCore};

use crate::aead::{self, NONCE_LEN, TAG_LEN};
use crate::error::{CryptoError, Result};
use crate::kdf::{derive_spacekey_kek, KEY_LEN};
use crate::keypair::KeyPair;

/// 封装结构版本号。
pub const WRAP_VERSION: u8 = 0x01;

/// 临时公钥长度。
pub const EPH_PK_LEN: usize = KEY_LEN;

/// 封装后固定总长度：1 + 32 + 24 + 32 + 16 = 105。
pub const WRAP_LEN: usize = 1 + EPH_PK_LEN + NONCE_LEN + KEY_LEN + TAG_LEN;

const OFFSET_EPH: usize = 1;
const OFFSET_NONCE: usize = OFFSET_EPH + EPH_PK_LEN;
const OFFSET_CT: usize = OFFSET_NONCE + NONCE_LEN;

/// 用收件人公钥封装空间密钥，随机生成临时密钥与 nonce。
pub fn wrap_space_key(
    recipient_pk: &[u8; KEY_LEN],
    space_key: &[u8; KEY_LEN],
    aad: &[u8],
) -> Result<Vec<u8>> {
    let eph = KeyPair::generate();
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    wrap_space_key_with(recipient_pk, &eph, &nonce, space_key, aad)
}

/// 使用指定的临时密钥与 nonce 封装。
///
/// ⚠️ 仅供测试向量使用。生产路径必须走 [`wrap_space_key`]。
pub fn wrap_space_key_with(
    recipient_pk: &[u8; KEY_LEN],
    eph: &KeyPair,
    nonce: &[u8; NONCE_LEN],
    space_key: &[u8; KEY_LEN],
    aad: &[u8],
) -> Result<Vec<u8>> {
    let eph_pk = eph.public_bytes();
    let shared = eph.diffie_hellman(recipient_pk);
    let kek = derive_spacekey_kek(&shared, &eph_pk, recipient_pk)?;

    let ct = aead::seal_raw(&kek, nonce, aad, space_key)?;
    debug_assert_eq!(ct.len(), KEY_LEN + TAG_LEN);

    let mut out = Vec::with_capacity(WRAP_LEN);
    out.push(WRAP_VERSION);
    out.extend_from_slice(&eph_pk);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// 用收件人自己的私钥解封装。
pub fn unwrap_space_key(me: &KeyPair, blob: &[u8], aad: &[u8]) -> Result<[u8; KEY_LEN]> {
    if blob.len() != WRAP_LEN {
        return Err(CryptoError::MalformedWrappedKey);
    }
    if blob[0] != WRAP_VERSION {
        return Err(CryptoError::MalformedWrappedKey);
    }

    let eph_pk: [u8; KEY_LEN] = blob[OFFSET_EPH..OFFSET_NONCE]
        .try_into()
        .map_err(|_| CryptoError::MalformedWrappedKey)?;

    let nonce: &[u8; NONCE_LEN] = blob[OFFSET_NONCE..OFFSET_CT]
        .try_into()
        .map_err(|_| CryptoError::MalformedWrappedKey)?;

    let ct = &blob[OFFSET_CT..];

    let shared = me.diffie_hellman(&eph_pk);
    let my_pk = me.public_bytes();
    let kek = derive_spacekey_kek(&shared, &eph_pk, &my_pk)?;

    let plain = aead::open_raw(&kek, nonce, aad, ct)?;

    plain
        .try_into()
        .map_err(|_| CryptoError::MalformedWrappedKey)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aad() -> Vec<u8> {
        crate::aad::wrap("space-001", "user-001", 1)
    }

    #[test]
    fn 往返一致() {
        let me = KeyPair::generate();
        let space_key = [9u8; KEY_LEN];

        let blob = wrap_space_key(&me.public_bytes(), &space_key, &aad()).unwrap();
        assert_eq!(blob.len(), WRAP_LEN);

        let got = unwrap_space_key(&me, &blob, &aad()).unwrap();
        assert_eq!(got, space_key);
    }

    #[test]
    fn 同一个空间密钥可分别封装给多人() {
        let alice = KeyPair::generate();
        let bob = KeyPair::generate();
        let space_key = [3u8; KEY_LEN];

        let for_alice = wrap_space_key(
            &alice.public_bytes(),
            &space_key,
            &crate::aad::wrap("s", "alice", 1),
        )
        .unwrap();
        let for_bob = wrap_space_key(
            &bob.public_bytes(),
            &space_key,
            &crate::aad::wrap("s", "bob", 1),
        )
        .unwrap();

        assert_eq!(
            unwrap_space_key(&alice, &for_alice, &crate::aad::wrap("s", "alice", 1)).unwrap(),
            space_key
        );
        assert_eq!(
            unwrap_space_key(&bob, &for_bob, &crate::aad::wrap("s", "bob", 1)).unwrap(),
            space_key
        );
    }

    #[test]
    fn 拿别人的包裹解不开() {
        let alice = KeyPair::generate();
        let mallory = KeyPair::generate();
        let space_key = [5u8; KEY_LEN];

        let for_alice = wrap_space_key(&alice.public_bytes(), &space_key, &aad()).unwrap();

        assert!(matches!(
            unwrap_space_key(&mallory, &for_alice, &aad()),
            Err(CryptoError::DecryptFailed)
        ));
    }

    #[test]
    fn aad_上下文不匹配必须失败() {
        let me = KeyPair::generate();
        let space_key = [1u8; KEY_LEN];
        let blob = wrap_space_key(&me.public_bytes(), &space_key, &aad()).unwrap();

        // 搬到另一个空间
        let other_space = crate::aad::wrap("space-999", "user-001", 1);
        assert!(unwrap_space_key(&me, &blob, &other_space).is_err());

        // 回滚到旧密钥版本
        let old_version = crate::aad::wrap("space-001", "user-001", 0);
        assert!(unwrap_space_key(&me, &blob, &old_version).is_err());
    }

    #[test]
    fn 篡改任意字节必须失败() {
        let me = KeyPair::generate();
        let blob = wrap_space_key(&me.public_bytes(), &[7u8; KEY_LEN], &aad()).unwrap();

        for i in 0..blob.len() {
            let mut bad = blob.clone();
            bad[i] ^= 0x01;
            // 改动 eph_pk 或 nonce 会导致解出错误 KEK；改动 ct 会认证失败；
            // 改动版本号会被格式校验拦下。无论如何都不能成功。
            assert!(
                unwrap_space_key(&me, &bad, &aad()).is_err(),
                "第 {i} 字节被篡改却仍解封装成功"
            );
        }
    }

    #[test]
    fn 长度不符被拒绝() {
        let me = KeyPair::generate();
        assert!(matches!(
            unwrap_space_key(&me, &[WRAP_VERSION; WRAP_LEN - 1], &aad()),
            Err(CryptoError::MalformedWrappedKey)
        ));
        assert!(matches!(
            unwrap_space_key(&me, &[WRAP_VERSION; WRAP_LEN + 1], &aad()),
            Err(CryptoError::MalformedWrappedKey)
        ));
    }
}
