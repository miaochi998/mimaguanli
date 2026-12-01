//! 打码规则。
//!
//! # 这是 UI 行为，不是安全边界
//!
//! 打码只发生在**渲染时**。数据在内存里始终是明文，存储里始终是密文。
//! 谁能看到某张卡，由「他在不在这个空间」决定，不由「界面是不是星号」决定。
//!
//! 因此：**绝不把打码后的字符串写回存储**，否则数据就真的丢了。

use crate::model::FieldKind;

/// 按字段类型打码。
pub fn mask(kind: FieldKind, value: &str) -> String {
    match kind {
        FieldKind::Plain => value.to_string(),
        // 固定 8 个星号：连长度都不泄露
        FieldKind::Password => "********".to_string(),
        FieldKind::Phone => partial(value, 3, 2, 6),
        FieldKind::Account => partial(value, 3, 2, 6),
        FieldKind::Sensitive => partial(value, 1, 1, 3),
        FieldKind::Email => mask_email(value),
    }
}

/// 保留首尾若干字符，中间用星号填充。
///
/// `min_len` 是「低于这个长度就全遮」的阈值——短账号如果还露首尾，
/// 等于没遮（比如 4 位账号露 3 位）。
fn partial(value: &str, head: usize, tail: usize, min_len: usize) -> String {
    if value.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = value.chars().collect();
    if chars.len() < min_len || chars.len() <= head + tail {
        return "*".repeat(chars.len());
    }
    let h: String = chars[..head].iter().collect();
    let t: String = chars[chars.len() - tail..].iter().collect();
    let mid = "*".repeat(chars.len() - head - tail);
    format!("{h}{mid}{t}")
}

fn mask_email(value: &str) -> String {
    match value.split_once('@') {
        Some((local, domain)) => {
            let first: String = local.chars().take(1).collect();
            format!("{first}***@{domain}")
        }
        None => partial(value, 1, 1, 3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 密码连长度都不泄露() {
        assert_eq!(mask(FieldKind::Password, "abc"), "********");
        assert_eq!(
            mask(FieldKind::Password, "a-very-long-password"),
            "********"
        );
    }

    #[test]
    fn 手机号保留前3后2() {
        assert_eq!(mask(FieldKind::Phone, "18562356986"), "185******86");
    }

    #[test]
    fn 账号保留前3后2() {
        assert_eq!(
            mask(FieldKind::Account, "999999999999999999"),
            format!("999{}99", "*".repeat(13))
        );
    }

    #[test]
    fn 短账号整体遮蔽() {
        // 4 位账号露首尾等于没遮
        assert_eq!(mask(FieldKind::Account, "1234"), "****");
        assert_eq!(mask(FieldKind::Account, "12345"), "*****");
    }

    #[test]
    fn 邮箱保留首字母与域名() {
        assert_eq!(mask(FieldKind::Email, "aaaaaaaaaa@163.com"), "a***@163.com");
    }

    #[test]
    fn 敏感信息保留首尾各一字() {
        assert_eq!(mask(FieldKind::Sensitive, "张三丰"), "张*丰");
        assert_eq!(
            mask(FieldKind::Sensitive, "张三丰李四"),
            format!("张{}四", "*".repeat(3))
        );
    }

    #[test]
    fn 普通文本不遮() {
        assert_eq!(mask(FieldKind::Plain, "中国农业银行"), "中国农业银行");
    }

    #[test]
    fn 空值返回空串() {
        assert_eq!(mask(FieldKind::Phone, ""), "");
        assert_eq!(mask(FieldKind::Email, ""), "");
        assert_eq!(mask(FieldKind::Plain, ""), "");
    }

    #[test]
    fn 中文字符按字计而不是按字节() {
        // 如果按字节算，「中国农业银行」是 18 字节，会算出错误的星号数量
        let masked = mask(FieldKind::Sensitive, "中国农业银行");
        assert_eq!(masked.chars().count(), 6, "应按字符数计：{masked}");
    }
}
