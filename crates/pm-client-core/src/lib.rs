//! # pm-client-core
//!
//! 客户端核心：解锁会话、卡片加解密、加密本地缓存、增量同步合并。
//!
//! **不含网络，也不含 UI。** 网络由调用方实现（把服务器 JSON 喂给
//! `SyncBatch`），UI 由 Tauri / Web / 安卓各自实现。
//!
//! ## 密钥从不落盘
//!
//! `Session` 里的密钥全部包在 `Zeroizing` 中，drop 时自动清零。
//! 缓存文件里**不包含任何空间密钥**——每次解锁都要重新从服务器上的
//! 封装里解出来。

#![deny(unsafe_code)]

pub mod cache;
pub mod vault;
pub mod view;
pub mod wire;

pub use cache::{CacheData, CachedItem, CachedSpace};
pub use vault::{Session, SpaceEnvelope, SyncBatch, UnlockBundle};
pub use view::{
    build_sections, item_detail, item_view, kind_str, session_info, FieldView, ItemDetailView,
    ItemView, SectionView, SessionInfo, SpaceView,
};
pub use wire::{decode_plain, encode_plain, ItemPlain};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("加密错误：{0}")]
    Crypto(#[from] pm_crypto::CryptoError),

    #[error("序列化错误：{0}")]
    Serialization(String),

    #[error("不支持的格式版本：{0}（客户端需要升级）")]
    UnsupportedVersion(u32),

    #[error("空间密钥不存在（可能已被撤销权限）")]
    SpaceNotFound,

    #[error("私钥密文格式错误")]
    BadPrivateKey,

    #[error("空间名解密失败")]
    BadSpaceName,

    #[error("非法 id：{0}")]
    BadId(String),

    #[error("base64 解码失败")]
    BadBase64,

    #[error("io 错误：{0}")]
    Io(String),

    #[error("缓存解密失败（主密码变了，或文件损坏）")]
    CacheDecrypt,
}

pub type Result<T> = std::result::Result<T, ClientError>;
