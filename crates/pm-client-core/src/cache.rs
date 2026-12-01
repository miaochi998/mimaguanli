//! 加密本地缓存。
//!
//! # 设计要点
//!
//! 1. **磁盘上永远只有密文。** 明文只在内存。
//! 2. **缓存里没有空间密钥。** `space_key` 每次解锁都重新从服务器封装解出来，
//!    所以即使缓存文件被单独拿走，攻击者也拿不到空间密钥。
//! 3. **原子写入。** 先写临时文件再 rename，防止断电写出半个文件。

use std::path::Path;

use pm_crypto::{aad, aead};
use serde::{Deserialize, Serialize};

use crate::{ClientError, Result};

/// 缓存内容（明文形态，仅在内存存在）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheData {
    /// 同步游标。
    pub last_seq: i64,
    pub spaces: Vec<CachedSpace>,
    pub items: Vec<CachedItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedSpace {
    pub id: String,
    pub name: String,
    pub role: String,
    pub key_version: u32,
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedItem {
    pub id: String,
    pub space_id: String,
    pub title: String,
    pub raw: String,
    pub tags: Vec<String>,
    pub seq: i64,
}

/// 把缓存加密成字节（不写盘）。
pub fn seal(data: &CacheData, cache_key: &[u8; 32]) -> Result<Vec<u8>> {
    let plain = serde_json::to_vec(data).map_err(|e| ClientError::Serialization(e.to_string()))?;
    Ok(aead::seal(cache_key, aad::cache(), &plain)?)
}

/// 解密缓存字节。
pub fn open(sealed: &[u8], cache_key: &[u8; 32]) -> Result<CacheData> {
    let plain =
        aead::open(cache_key, aad::cache(), sealed).map_err(|_| ClientError::CacheDecrypt)?;
    serde_json::from_slice(&plain).map_err(|e| ClientError::Serialization(e.to_string()))
}

/// 原子写入缓存文件。
pub fn save_to_path(path: &Path, data: &CacheData, cache_key: &[u8; 32]) -> Result<()> {
    let sealed = seal(data, cache_key)?;

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| ClientError::Io(e.to_string()))?;
    }

    let tmp = path.with_extension("pmenc.tmp");
    std::fs::write(&tmp, &sealed).map_err(|e| ClientError::Io(e.to_string()))?;
    std::fs::rename(&tmp, path).map_err(|e| ClientError::Io(e.to_string()))?;
    Ok(())
}

/// 读取缓存文件。文件不存在返回 `Ok(None)`。
pub fn load_from_path(path: &Path, cache_key: &[u8; 32]) -> Result<Option<CacheData>> {
    if !path.exists() {
        return Ok(None);
    }
    let sealed = std::fs::read(path).map_err(|e| ClientError::Io(e.to_string()))?;
    Ok(Some(open(&sealed, cache_key)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> CacheData {
        CacheData {
            last_seq: 42,
            spaces: vec![CachedSpace {
                id: "s1".into(),
                name: "财务".into(),
                role: "write".into(),
                key_version: 1,
                locked: false,
            }],
            items: vec![CachedItem {
                id: "i1".into(),
                space_id: "s1".into(),
                title: "磐实".into(),
                raw: "登录密码：x".into(),
                tags: vec!["银行".into()],
                seq: 41,
            }],
        }
    }

    #[test]
    fn 加解密往返() {
        let key = [7u8; 32];
        let sealed = seal(&sample(), &key).unwrap();
        let back = open(&sealed, &key).unwrap();
        assert_eq!(sample(), back);
    }

    #[test]
    fn 密文里不含明文() {
        let key = [7u8; 32];
        let sealed = seal(&sample(), &key).unwrap();
        // 缓存里绝不能出现「财务」「磐实」这些明文
        let as_text = String::from_utf8_lossy(&sealed);
        assert!(!as_text.contains("财务"), "缓存密文中泄露了空间名");
        assert!(!as_text.contains("磐实"), "缓存密文中泄露了卡片标题");
    }

    #[test]
    fn 错误密钥解不开() {
        let sealed = seal(&sample(), &[7u8; 32]).unwrap();
        assert!(matches!(
            open(&sealed, &[8u8; 32]),
            Err(ClientError::CacheDecrypt)
        ));
    }

    #[test]
    fn 文件往返与缺失返回_none() {
        let dir = std::env::temp_dir().join(format!("pm-cache-{}", uuid::Uuid::new_v4()));
        let path = dir.join("cache.pmenc");
        let key = [3u8; 32];

        assert!(load_from_path(&path, &key).unwrap().is_none());

        save_to_path(&path, &sample(), &key).unwrap();
        let loaded = load_from_path(&path, &key).unwrap().unwrap();
        assert_eq!(sample(), loaded);

        // 临时文件不应残留
        assert!(!path.with_extension("pmenc.tmp").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
