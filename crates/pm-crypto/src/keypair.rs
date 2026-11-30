//! X25519 长期密钥对。
//!
//! 每个用户一对。私钥 `sk` 用 `enc_key` 加密后存服务器（见 `aad::privkey`），
//! 公钥 `pk` 公开，用于接收空间密钥的封装。

use rand_core::OsRng;
use x25519_dalek::{PublicKey, StaticSecret};

use crate::kdf::KEY_LEN;

/// 用户长期密钥对。
///
/// 内部 `StaticSecret` 在 drop 时自动清零（x25519-dalek 的 zeroize 支持）。
pub struct KeyPair {
    secret: StaticSecret,
}

impl KeyPair {
    /// 生成新的随机密钥对。
    pub fn generate() -> Self {
        Self {
            secret: StaticSecret::random_from_rng(OsRng),
        }
    }

    /// 从已有字节恢复（例如从服务器取回并解密后的私钥）。
    pub fn from_secret_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self {
            secret: StaticSecret::from(bytes),
        }
    }

    /// 公钥字节（可公开）。
    pub fn public_bytes(&self) -> [u8; KEY_LEN] {
        PublicKey::from(&self.secret).to_bytes()
    }

    /// 导出私钥字节。
    ///
    /// ⚠️ 调用方持有返回值期间，这份字节就是明文私钥；用完之后必须清零，
    /// 并且**绝不能**写日志、写磁盘、或放进任何网络请求。
    pub fn secret_bytes(&self) -> [u8; KEY_LEN] {
        self.secret.to_bytes()
    }

    /// 与对端公钥做 X25519 密钥交换。
    pub fn diffie_hellman(&self, their_public: &[u8; KEY_LEN]) -> [u8; KEY_LEN] {
        let pk = PublicKey::from(*their_public);
        self.secret.diffie_hellman(&pk).to_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 双方交换得到相同共享密钥() {
        let alice = KeyPair::generate();
        let bob = KeyPair::generate();

        let s1 = alice.diffie_hellman(&bob.public_bytes());
        let s2 = bob.diffie_hellman(&alice.public_bytes());

        assert_eq!(s1, s2, "X25519 的共享密钥必须对称");
    }

    #[test]
    fn 不同密钥对产生不同共享密钥() {
        let alice = KeyPair::generate();
        let bob = KeyPair::generate();
        let carol = KeyPair::generate();

        assert_ne!(
            alice.diffie_hellman(&bob.public_bytes()),
            alice.diffie_hellman(&carol.public_bytes())
        );
    }

    #[test]
    fn 从字节恢复后公钥一致() {
        let kp = KeyPair::generate();
        let restored = KeyPair::from_secret_bytes(kp.secret_bytes());
        assert_eq!(kp.public_bytes(), restored.public_bytes());
    }
}
