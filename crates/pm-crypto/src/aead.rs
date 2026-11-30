//! 对称加密：XChaCha20-Poly1305。
//!
//! # 两种输出形态
//!
//! 1. **带封装头**（`seal` / `open`）：`version(1) || nonce(24) || ciphertext+tag`
//!    所有落盘或传输的密文都用这个形态，头部自带随机 nonce，调用方不必操心。
//! 2. **裸密文**（`seal_raw` / `open_raw`）：只有 `ciphertext+tag`，nonce 由调用方
//!    提供。空间密钥封装（`wrap.rs`）需要把 nonce 放进它自己的结构里，用这个。
//!
//! ## 为什么用 XChaCha20 而不是 ChaCha20
//!
//! XChaCha20 的 nonce 是 24 字节，随机生成足够长，不必担心碰撞；12 字节 nonce 的
//! ChaCha20 在大数据量或密钥复用时存在 nonce 重用的风险。这里明文可能很大
//! （整卡），且密钥长期复用，所以选 XChaCha20。

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand_core::{OsRng, RngCore};

use crate::error::{CryptoError, Result};
use crate::kdf::KEY_LEN;

/// nonce 长度（XChaCha20 标准）。
pub const NONCE_LEN: usize = 24;

/// Poly1305 认证标签长度。
pub const TAG_LEN: usize = 16;

/// 密文封装版本号。任何格式变化都必须递增。
pub const VERSION: u8 = 0x01;

/// 带封装头的最小长度：版本 + nonce + 标签（空明文时）。
pub const MIN_SEALED_LEN: usize = 1 + NONCE_LEN + TAG_LEN;

fn cipher(key: &[u8; KEY_LEN]) -> Result<XChaCha20Poly1305> {
    // KEY_LEN 恒为 32，不会失败；仍然显式处理以免 unwrap。
    XChaCha20Poly1305::new_from_slice(key).map_err(|_| CryptoError::DecryptFailed)
}

/// 裸加密：返回 `ciphertext || tag`，不带头部。
pub fn seal_raw(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let c = cipher(key)?;
    c.encrypt(
        XNonce::from_slice(nonce),
        Payload {
            msg: plaintext,
            aad,
        },
    )
    .map_err(|_| CryptoError::DecryptFailed)
}

/// 裸解密：输入 `ciphertext || tag`。
pub fn open_raw(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>> {
    // 比标签还短的数据不可能是合法密文，属于格式错误而非认证失败。
    // 区分这两者是有意义的：前者是数据损坏/版本错乱，后者才可能是攻击。
    if ciphertext.len() < TAG_LEN {
        return Err(CryptoError::MalformedCiphertext);
    }
    let c = cipher(key)?;
    c.decrypt(
        XNonce::from_slice(nonce),
        Payload {
            msg: ciphertext,
            aad,
        },
    )
    .map_err(|_| CryptoError::DecryptFailed)
}

/// 加密并封装头部，nonce 随机生成。
pub fn seal(key: &[u8; KEY_LEN], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    seal_with_nonce(key, &nonce, aad, plaintext)
}

/// 加密并封装头部，使用调用方给定的 nonce。
///
/// ⚠️ 仅供测试向量与确定性场景使用。生产路径必须走 [`seal`]，
/// 因为同一个 (key, nonce) 组合加密两次会彻底破坏安全性。
pub fn seal_with_nonce(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let ct = seal_raw(key, nonce, aad, plaintext)?;
    let mut out = Vec::with_capacity(MIN_SEALED_LEN + plaintext.len());
    out.push(VERSION);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// 解析封装头部，返回 (nonce, 密文)。
fn parse_sealed(sealed: &[u8]) -> Result<(&[u8; NONCE_LEN], &[u8])> {
    if sealed.len() < MIN_SEALED_LEN {
        return Err(CryptoError::MalformedCiphertext);
    }
    if sealed[0] != VERSION {
        return Err(CryptoError::MalformedCiphertext);
    }
    let nonce: &[u8; NONCE_LEN] = sealed[1..1 + NONCE_LEN]
        .try_into()
        .map_err(|_| CryptoError::MalformedCiphertext)?;
    Ok((nonce, &sealed[1 + NONCE_LEN..]))
}

/// 解密带封装头的密文。
pub fn open(key: &[u8; KEY_LEN], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    let (nonce, ct) = parse_sealed(sealed)?;
    open_raw(key, nonce, aad, ct)
}

/// 已封装密文的总长度。
pub fn sealed_len(plaintext_len: usize) -> usize {
    1 + NONCE_LEN + plaintext_len + TAG_LEN
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> [u8; KEY_LEN] {
        [42u8; KEY_LEN]
    }

    #[test]
    fn 往返一致() {
        let pt = b"999999999999999999";
        let aad = b"pm/item/v1ctx";
        let sealed = seal(&key(), aad, pt).unwrap();
        assert_eq!(sealed.len(), sealed_len(pt.len()));
        assert_eq!(sealed[0], VERSION);
        assert_eq!(open(&key(), aad, &sealed).unwrap(), pt);
    }

    #[test]
    fn 空明文也能往返() {
        let sealed = seal(&key(), b"aad", b"").unwrap();
        assert_eq!(sealed.len(), MIN_SEALED_LEN);
        assert_eq!(open(&key(), b"aad", &sealed).unwrap(), b"");
    }

    #[test]
    fn aad_不匹配必须失败() {
        let sealed = seal(&key(), b"pm/item/v1|space-A", b"secret").unwrap();
        assert!(matches!(
            open(&key(), b"pm/item/v1|space-B", &sealed),
            Err(CryptoError::DecryptFailed)
        ));
    }

    #[test]
    fn 篡改任意一个字节必须失败() {
        let sealed = seal(&key(), b"aad", b"secret-value").unwrap();
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 0x01;
            assert!(
                open(&key(), b"aad", &bad).is_err(),
                "第 {i} 字节被篡改却仍解密成功"
            );
        }
    }

    #[test]
    fn 错误密钥必须失败() {
        let sealed = seal(&key(), b"aad", b"secret").unwrap();
        let mut other = key();
        other[0] ^= 0xFF;
        assert!(open(&other, b"aad", &sealed).is_err());
    }

    #[test]
    fn 短密文与坏版本被拒绝() {
        assert!(matches!(
            open(&key(), b"aad", &[VERSION]),
            Err(CryptoError::MalformedCiphertext)
        ));
        let mut sealed = seal(&key(), b"aad", b"x").unwrap();
        sealed[0] = 0x02;
        assert!(matches!(
            open(&key(), b"aad", &sealed),
            Err(CryptoError::MalformedCiphertext)
        ));
    }

    #[test]
    fn 每次加密的nonce都不同() {
        let a = seal(&key(), b"aad", b"same").unwrap();
        let b = seal(&key(), b"aad", b"same").unwrap();
        assert_ne!(a, b, "相同明文两次加密结果必须不同（nonce 随机）");
    }

    #[test]
    fn 裸密文过短被判为格式错误() {
        let nonce = [0u8; NONCE_LEN];
        // 低于标签长度：数据本身就不成立
        assert!(matches!(
            open_raw(&key(), &nonce, b"aad", &[0u8; TAG_LEN - 1]),
            Err(CryptoError::MalformedCiphertext)
        ));
        // 刚好等于标签长度：格式合法但认证必然失败
        assert!(matches!(
            open_raw(&key(), &nonce, b"aad", &[0u8; TAG_LEN]),
            Err(CryptoError::DecryptFailed)
        ));
    }
}
