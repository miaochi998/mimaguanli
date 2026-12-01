//! 卡片模型。
//!
//! 核心设计（docs/02 §3）：**卡片 = 标题 + 自由正文**，字段是从正文里
//! 解析出来的派生数据，不落盘。这样解析规则改进后，全部历史数据自动受益。

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 用户在空间里的角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Read,
    Write,
    Admin,
}

impl Role {
    pub fn can_write(&self) -> bool {
        matches!(self, Role::Write | Role::Admin)
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "write" => Role::Write,
            "admin" => Role::Admin,
            _ => Role::Read,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Read => "read",
            Role::Write => "write",
            Role::Admin => "admin",
        }
    }
}

/// 空间（解密后的形态，只在内存中）。
#[derive(Debug, Clone)]
pub struct Space {
    pub id: Uuid,
    pub name: String,
    pub role: Role,
    pub key_version: u32,
    pub locked: bool,
}

/// 一张卡片（解密后的形态）。
#[derive(Debug, Clone)]
pub struct Item {
    pub id: Uuid,
    pub space_id: Uuid,
    /// 标题。默认取正文第一行，用户可改。
    pub title: String,
    /// 正文原文。**逐字保存，不做任何规范化**。
    pub raw_text: String,
    pub tags: Vec<String>,
    /// 服务端同步序号。
    pub seq: i64,
}

impl Item {
    /// 从正文解析出结构（每次打开都重新算，不缓存）。
    pub fn parsed(&self) -> crate::parse::ParsedCard {
        let mut p = crate::parse::parse(&self.raw_text);
        // 用户显式设置的标题优先于正文第一行
        if !self.title.is_empty() {
            p.title = Some(self.title.clone());
        }
        p
    }
}

/// 字段类型，决定打码方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    /// 密码：全遮，不泄露长度。
    Password,
    /// 手机号：前 3 后 2。
    Phone,
    /// 邮箱：保留首字符与域名。
    Email,
    /// 账号：前 3 后 2，过短时全遮。
    Account,
    /// 敏感信息（法人、身份证等）：前 1 后 1。
    Sensitive,
    /// 普通文本。
    Plain,
}

/// 一个字段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub label: String,
    pub value: String,
    pub kind: FieldKind,
    /// 所属分组标题。`None` 表示在顶层。
    pub section: Option<String>,
    /// 在原文中的行号（1 起），用于定位与高亮。
    pub line_no: usize,
}

/// 一个分组。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedSection {
    pub title: String,
    pub fields: Vec<Field>,
}
