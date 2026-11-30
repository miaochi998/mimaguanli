//! 统一错误类型。
//!
//! 原则：**错误信息不含任何敏感数据**。密码、密钥、明文一律不进入错误字符串，
//! 否则可能经由日志泄露。因此所有错误只描述「哪一步失败了」。

use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CryptoError {
    #[error("Argon2 参数非法：{0}")]
    InvalidKdfParams(String),

    #[error("Argon2 派生失败")]
    KdfFailed,

    #[error("HKDF 派生失败")]
    HkdfFailed,

    #[error("密文格式错误：长度不足或版本号不匹配")]
    MalformedCiphertext,

    #[error("解密失败：密钥错误、数据被篡改，或 AAD 上下文不匹配")]
    DecryptFailed,

    #[error("公钥封装格式错误")]
    MalformedWrappedKey,

    #[error("随机数生成失败")]
    RngFailed,
}

pub type Result<T> = std::result::Result<T, CryptoError>;
