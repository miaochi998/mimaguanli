//! # pm-crypto
//!
//! mimaguanli 项目**唯一**的加密实现。服务端、桌面端、Web 端（WASM）、安卓端
//! （uniffi）全部共用这一份代码——这是「两端实现两套加密迟早不一致」的唯一解。
//!
//! ## 密钥层级
//!
//! ```text
//! 主密码 ──Argon2id──▶ MK ──HKDF──┬─▶ auth_key   （上传，服务端二次哈希）
//!                                 ├─▶ enc_key    （永不上传，解开私钥）
//!                                 └─▶ cache_key  （本地缓存）
//!
//! enc_key ──解开──▶ sk（X25519 私钥）
//! sk ──解封装──▶ space_key（每空间一把）
//! space_key ──▶ 卡片密文
//! ```
//!
//! ## 使用顺序（典型注册流程）
//!
//! ```no_run
//! use pm_crypto::{aead, aad, kdf, KeyPair, KdfParams};
//!
//! let salt = [0u8; pm_crypto::SALT_LEN];       // 实际应随机生成
//! let mk = kdf::derive_master_key(b"my master password", &salt, KdfParams::DEFAULT).unwrap();
//! let auth_key = kdf::derive_auth_key(&mk).unwrap();   // 发给服务器
//! let enc_key  = kdf::derive_enc_key(&mk).unwrap();    // 留在本地
//!
//! let user_kp = KeyPair::generate();
//! let enc_private_key = aead::seal(&enc_key, aad::privkey(), &user_kp.secret_bytes()).unwrap();
//! // enc_private_key 与 user_kp.public_bytes() 一起上传
//! ```
//!
//! ## 三条不可违反的规则
//!
//! 1. `enc_key` / `sk` / `space_key` / `recovery_key` **绝不上传**。
//! 2. 任何密文都必须带 AAD；没有 AAD 的密文是可以被搬运的。
//! 3. 参数与 `docs/03-安全与密钥体系.md` §3 是契约，改动等于破坏所有已有数据。

#![deny(unsafe_code)]
#![warn(clippy::all)]

pub mod aad;
pub mod aead;
pub mod error;
pub mod kdf;
pub mod keypair;
pub mod wrap;

pub use error::{CryptoError, Result};
pub use kdf::{KdfParams, KEY_LEN, SALT_LEN};
pub use keypair::KeyPair;

/// 生成密码学安全的随机字节。
///
/// 所有需要随机性的地方（盐、恢复码、token）都必须走这里，
/// 不允许使用时间戳、递增计数器之类的「伪随机」。
pub fn random_bytes<const N: usize>() -> [u8; N] {
    use rand_core::{OsRng, RngCore};
    let mut buf = [0u8; N];
    OsRng.fill_bytes(&mut buf);
    buf
}

/// 生成恢复码的 32 字节随机值。
pub fn generate_recovery_code() -> [u8; KEY_LEN] {
    random_bytes::<KEY_LEN>()
}

/// 生成 KDF 盐。
pub fn generate_salt() -> [u8; SALT_LEN] {
    random_bytes::<SALT_LEN>()
}
