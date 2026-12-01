//! 卡片明文的线上格式。
//!
//! 卡片的明文在客户端序列化后整体加密，服务器只看到密文块。
//! 这里定义的是**加密前**的明文结构，必须满足两条：
//!
//! 1. **可扩展**：带版本号，将来加字段不破坏旧数据。
//! 2. **无损**：`raw` 逐字保存，解析派生数据不进这里（派生物由 `pm-core` 每次重算）。

use serde::{Deserialize, Serialize};

/// 当前明文格式版本。
pub const PLAIN_VERSION: u32 = 1;

/// 一张卡片的明文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemPlain {
    /// 格式版本。
    pub v: u32,
    /// 标题。
    pub title: String,
    /// 正文原文，逐字保存。
    pub raw: String,
    /// 标签。
    #[serde(default)]
    pub tags: Vec<String>,
}

impl ItemPlain {
    pub fn new(title: impl Into<String>, raw: impl Into<String>) -> Self {
        Self {
            v: PLAIN_VERSION,
            title: title.into(),
            raw: raw.into(),
            tags: Vec::new(),
        }
    }

    pub fn with_tags(mut self, tags: Vec<String>) -> Self {
        self.tags = tags;
        self
    }
}

/// 序列化为字节。
pub fn encode_plain(p: &ItemPlain) -> crate::Result<Vec<u8>> {
    serde_json::to_vec(p).map_err(|e| crate::ClientError::Serialization(e.to_string()))
}

/// 从字节反序列化，并校验格式版本。
pub fn decode_plain(bytes: &[u8]) -> crate::Result<ItemPlain> {
    let p: ItemPlain = serde_json::from_slice(bytes)
        .map_err(|e| crate::ClientError::Serialization(e.to_string()))?;

    if p.v > PLAIN_VERSION {
        return Err(crate::ClientError::UnsupportedVersion(p.v));
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 往返一致且保留每一行() {
        let raw =
            "磐实新材料支付宝\n\n账户名称:濮阳某某\n登录密码：bbbb\n\n备注：含中文与符号 。，！";
        let p = ItemPlain::new("磐实", raw).with_tags(vec!["银行".into()]);
        let bytes = encode_plain(&p).unwrap();
        let back = decode_plain(&bytes).unwrap();
        assert_eq!(p, back);
        assert_eq!(back.raw, raw, "正文必须逐字保留");
    }

    #[test]
    fn 超前版本被拒绝() {
        let p = ItemPlain {
            v: 99,
            title: "x".into(),
            raw: "y".into(),
            tags: vec![],
        };
        let bytes = serde_json::to_vec(&p).unwrap();
        assert!(matches!(
            decode_plain(&bytes),
            Err(crate::ClientError::UnsupportedVersion(99))
        ));
    }

    #[test]
    fn 坏_json_报序列化错误() {
        assert!(matches!(
            decode_plain(b"not json"),
            Err(crate::ClientError::Serialization(_))
        ));
    }
}
