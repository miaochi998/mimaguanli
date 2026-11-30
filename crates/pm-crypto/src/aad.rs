//! AAD（附加认证数据）构造。
//!
//! # 为什么需要 AAD
//!
//! 只加密不绑定上下文，攻击者可以做「密文搬运」：把 A 空间的卡片密文原样
//! 写到 B 空间那一行，或把旧版本的密文覆盖到新版本上。服务端不持有密钥，
//! 它无法分辨这两段密文是不是属于这里。
//!
//! 解决办法：把「这段密文属于谁」编码进 AAD。解密时若上下文对不上，
//! Poly1305 认证直接失败——攻击者搬过去也解不开。
//!
//! # 编码格式
//!
//! 每个字段前置 2 字节小端长度，再拼内容。这样 `("ab","c")` 与 `("a","bc")`
//! 编码结果必定不同，不存在拼接歧义。整数用 4 字节小端。
//!
//! ```text
//! aad_item = b"pm/item/v1" || len(space_id) || space_id || len(item_id) || item_id || key_version(le)
//! ```

/// 字段长度前缀上限（2 字节）。
fn push_field(buf: &mut Vec<u8>, bytes: &[u8]) {
    let len = u16::try_from(bytes.len()).expect("AAD 字段超过 65535 字节，说明调用方传错了");
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(bytes);
}

fn build(prefix: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(prefix.len() + 16);
    buf.extend_from_slice(prefix);
    buf
}

/// 用户私钥密文（不随上下文变化）。
pub fn privkey() -> &'static [u8] {
    b"pm/privkey/v1"
}

/// 本地缓存密文（不随上下文变化）。
pub fn cache() -> &'static [u8] {
    b"pm/cache/v1"
}

/// 空间名称密文。
pub fn space(space_id: &str) -> Vec<u8> {
    let mut buf = build(b"pm/space/v1");
    push_field(&mut buf, space_id.as_bytes());
    buf
}

/// 卡片密文。绑定空间、卡片 id、密钥版本三者，缺一不可。
pub fn item(space_id: &str, item_id: &str, key_version: u32) -> Vec<u8> {
    let mut buf = build(b"pm/item/v1");
    push_field(&mut buf, space_id.as_bytes());
    push_field(&mut buf, item_id.as_bytes());
    buf.extend_from_slice(&key_version.to_le_bytes());
    buf
}

/// 空间密钥封装。绑定收件人，防止把一个成员的封装挪给另一个成员。
///
/// 前缀与 HKDF 的 `pm/spacekey/v1` 刻意区分开：前者用于 AAD 认证，
/// 后者用于从 ECDH 共享密钥派生 KEK，两个用途不能共用同一字符串。
pub fn wrap(space_id: &str, recipient_id: &str, key_version: u32) -> Vec<u8> {
    let mut buf = build(b"pm/spacekey-aad/v1");
    push_field(&mut buf, space_id.as_bytes());
    push_field(&mut buf, recipient_id.as_bytes());
    buf.extend_from_slice(&key_version.to_le_bytes());
    buf
}

/// 用恢复码加密的 enc_key 密文。绑定用户。
///
/// 注意：前缀刻意与 HKDF 的 `pm/recovery/v1` 区分开，避免两个不同用途
/// 共用同一个字符串造成误用。
pub fn recovery_blob(user_id: &str) -> Vec<u8> {
    let mut buf = build(b"pm/recovery-blob/v1");
    push_field(&mut buf, user_id.as_bytes());
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 不同拼接不含歧义() {
        // ("ab", "c") 与 ("a", "bc") 必须产生不同的 AAD
        let a = item("ab", "c", 1);
        let b = item("a", "bc", 1);
        assert_ne!(a, b, "长度前缀必须消除拼接歧义");
    }

    #[test]
    fn 密钥版本参与绑定() {
        assert_ne!(item("s1", "i1", 1), item("s1", "i1", 2));
    }

    #[test]
    fn 收件人参与绑定() {
        assert_ne!(wrap("s1", "u1", 1), wrap("s1", "u2", 1));
    }
}
