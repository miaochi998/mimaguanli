//! 粘贴解析：把用户粘进来的一段文本，切成「标题 / 分组 / 字段」。
//!
//! # 设计原则
//!
//! **宁可少识别，也不能认错。**
//!
//! 认错的字段（比如把公司名识别成账号、把备注识别成密码）比不识别糟糕得多：
//! 用户会看到一段被莫名打码的文字，然后不信任这个软件。而不识别只是少了个星号。
//!
//! 因此这里所有判定都偏保守：标签要短、值要像、分组之前必须是空行。

use crate::model::{Field, FieldKind, ParsedSection};

/// 解析结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCard {
    /// 卡片标题（正文里没有标题时为 `None`）。
    pub title: Option<String>,
    /// 分组列表（按出现顺序）。
    pub sections: Vec<ParsedSection>,
    /// 扁平字段列表（每个字段自己带 `section`，便于搜索与打码）。
    pub fields: Vec<Field>,
    /// 没能识别的行，原样保留。
    pub leftover: Vec<String>,
}

/// 解析一段正文。
pub fn parse(raw: &str) -> ParsedCard {
    let mut title: Option<String> = None;
    let mut fields: Vec<Field> = Vec::new();
    let mut leftover: Vec<String> = Vec::new();
    let mut sections: Vec<ParsedSection> = Vec::new();

    let mut current_section: Option<String> = None;
    let mut seen_content = false;
    let mut prev_blank = true;

    for (idx, raw_line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();

        if line.is_empty() {
            prev_blank = true;
            continue;
        }

        // ① 首个非空行、且没有冒号 → 卡片标题
        if !seen_content {
            seen_content = true;
            if split_kv(line).is_none() {
                title = Some(line.to_string());
                prev_blank = false;
                continue;
            }
        }

        // ② 有冒号 → 字段
        if let Some((label, value)) = split_kv(line) {
            if is_valid_label(&label) {
                let kind = infer_kind(&label, &value);
                fields.push(Field {
                    label,
                    value,
                    kind,
                    section: current_section.clone(),
                    line_no,
                });
                prev_blank = false;
                continue;
            }
        }

        // ③ 无冒号、前面是空行、足够短 → 分组标题
        if prev_blank && char_len(line) <= 30 && !line.contains('@') && !looks_numeric(line) {
            if !sections.iter().any(|s| s.title == line) {
                sections.push(ParsedSection {
                    title: line.to_string(),
                    fields: Vec::new(),
                });
            }
            current_section = Some(line.to_string());
            prev_blank = false;
            continue;
        }

        // ④ 无冒号但本身像个值（邮箱 / 手机 / 长数字）→ 匿名字段
        if let Some(kind) = looks_like_bare_value(line) {
            fields.push(Field {
                label: default_label(kind).to_string(),
                value: line.to_string(),
                kind,
                section: current_section.clone(),
                line_no,
            });
            prev_blank = false;
            continue;
        }

        // ⑤ 其余原样保留
        leftover.push(line.to_string());
        prev_blank = false;
    }

    // 把字段分配进各自分组
    for f in &fields {
        if let Some(sec) = &f.section {
            if let Some(s) = sections.iter_mut().find(|s| &s.title == sec) {
                s.fields.push(f.clone());
            }
        }
    }

    ParsedCard {
        title,
        sections,
        fields,
        leftover,
    }
}

// ---------------------------------------------------------------------------
// 基础判定
// ---------------------------------------------------------------------------

fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// 按第一个冒号（半角或全角）切分。
fn split_kv(line: &str) -> Option<(String, String)> {
    let (idx, ch) = line.char_indices().find(|(_, c)| *c == ':' || *c == '：')?;
    let label = line[..idx].trim().to_string();
    let value = line[idx + ch.len_utf8()..].trim().to_string();
    if label.is_empty() {
        return None;
    }
    Some((label, value))
}

/// 标签合法性：2~20 字符，不能是纯数字。
fn is_valid_label(label: &str) -> bool {
    let n = char_len(label);
    if !(2..=20).contains(&n) {
        return false;
    }
    if looks_numeric(label) {
        return false;
    }
    true
}

fn looks_numeric(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

fn is_phone(v: &str) -> bool {
    let chars: Vec<char> = v.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() != 11 {
        return false;
    }
    if !chars.iter().all(|c| c.is_ascii_digit()) {
        return false;
    }
    chars[0] == '1' && ('3'..='9').contains(&chars[1])
}

fn is_email(v: &str) -> bool {
    match v.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        None => false,
    }
}

/// 像不像一个「账号」：纯数字 6 位以上，或含数字且长度 >= 6 的字母数字串。
fn is_account_like(v: &str) -> bool {
    let s = v.trim();
    if s.is_empty() {
        return false;
    }
    let all_digit = s.chars().all(|c| c.is_ascii_digit());
    if all_digit {
        return char_len(s) >= 6;
    }
    let alnum = s.chars().all(|c| c.is_ascii_alphanumeric());
    alnum && char_len(s) >= 6 && s.chars().any(|c| c.is_ascii_digit())
}

fn looks_like_bare_value(line: &str) -> Option<FieldKind> {
    if is_email(line) {
        return Some(FieldKind::Email);
    }
    if is_phone(line) {
        return Some(FieldKind::Phone);
    }
    if is_account_like(line) && looks_numeric(line) {
        return Some(FieldKind::Account);
    }
    None
}

fn default_label(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Email => "邮箱",
        FieldKind::Phone => "手机",
        FieldKind::Account => "账号",
        _ => "值",
    }
}

/// 推断字段类型。
///
/// 顺序很重要：
/// 1. 标签明说是密码 → 密码
/// 2. **值本身**像手机/邮箱 → 手机/邮箱（值比标签更可信）
/// 3. 标签含关键词
/// 4. 值像账号 → 账号
fn infer_kind(label: &str, value: &str) -> FieldKind {
    let l = label.to_lowercase();

    if l.contains("密码") || l.contains("口令") || l.contains("pwd") || l.contains("pass") {
        return FieldKind::Password;
    }

    if is_phone(value) {
        return FieldKind::Phone;
    }
    if is_email(value) {
        return FieldKind::Email;
    }

    if l.contains("手机") || l.contains("电话") {
        return FieldKind::Phone;
    }
    if l.contains("邮箱") || l.contains("邮件") {
        return FieldKind::Email;
    }

    // ⚠️ 注意「法定代表人」并不包含「法人」这个子串（法·定·代·表·人），
    // 所以要同时匹配「法定代表」和「法人」。中文关键词不能想当然地嵌套。
    if l.contains("法定代表")
        || l.contains("法人")
        || l.contains("身份证")
        || l.contains("信用代码")
        || l.contains("地址")
    {
        return FieldKind::Sensitive;
    }

    if l.contains("账号")
        || l.contains("账户号")
        || l.contains("卡号")
        || l.contains("号码")
        || l.contains("编号")
        || l.ends_with("id")
    {
        return FieldKind::Account;
    }

    if is_account_like(value) {
        return FieldKind::Account;
    }

    FieldKind::Plain
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真实样本：用户实际就这么记的。
    const SAMPLE: &str = "磐实新材料支付宝、网商银行

账户名称:濮阳某某新材料有限公司
账户号码:999999999999999999
开户银行:中国农业银行股份有限公司濮阳华龙支行
法定代表人(单位负责人):张三

绑定的邮箱资料
aaaaaaaaaa@163.com
登录密码：bbbbbbbbbbbb
邮箱绑定的手机号：181324234234

AA抖音号资料
抖音ID：54654
绑定邮箱：654@lkj.com
绑定手机：18562356986
登录密码：555555555555
备注：用于某抖音店铺的千川投流，手机号在办公室的红色苹果手机中；";

    #[test]
    fn 真实样本_标题与分组正确() {
        let p = parse(SAMPLE);

        assert_eq!(p.title.as_deref(), Some("磐实新材料支付宝、网商银行"));

        let titles: Vec<&str> = p.sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, vec!["绑定的邮箱资料", "AA抖音号资料"]);
    }

    #[test]
    fn 真实样本_一张卡里的两个登录密码互不冲突() {
        let p = parse(SAMPLE);

        let passwords: Vec<&Field> = p
            .fields
            .iter()
            .filter(|f| f.kind == FieldKind::Password)
            .collect();

        assert_eq!(passwords.len(), 2, "应识别出两个登录密码");
        assert_eq!(passwords[0].section.as_deref(), Some("绑定的邮箱资料"));
        assert_eq!(passwords[1].section.as_deref(), Some("AA抖音号资料"));
        assert_eq!(passwords[0].value, "bbbbbbbbbbbb");
        assert_eq!(passwords[1].value, "555555555555");
    }

    #[test]
    fn 真实样本_半角与全角冒号都能识别() {
        let p = parse(SAMPLE);
        // 半角冒号：账户名称:xxx
        assert!(p.fields.iter().any(|f| f.label == "账户名称"));
        // 全角冒号：登录密码：xxx
        assert!(p.fields.iter().any(|f| f.label == "登录密码"));
    }

    #[test]
    fn 账户名称不应被当成账号打码() {
        let p = parse(SAMPLE);
        let f = p.fields.iter().find(|f| f.label == "账户名称").unwrap();
        assert_eq!(
            f.kind,
            FieldKind::Plain,
            "「账户名称」是公司名，打码会把公司名遮掉"
        );
        assert_eq!(f.value, "濮阳某某新材料有限公司");
    }

    #[test]
    fn 账户号码被识别为账号() {
        let p = parse(SAMPLE);
        let f = p.fields.iter().find(|f| f.label == "账户号码").unwrap();
        assert_eq!(f.kind, FieldKind::Account);
    }

    #[test]
    fn 法人被识别为敏感() {
        let p = parse(SAMPLE);
        let f = p
            .fields
            .iter()
            .find(|f| f.label.starts_with("法定代表人"))
            .unwrap();
        assert_eq!(f.kind, FieldKind::Sensitive);
        assert_eq!(f.value, "张三");
    }

    #[test]
    fn 匿名字段_裸邮箱() {
        let p = parse(SAMPLE);
        let f = p
            .fields
            .iter()
            .find(|f| f.label == "邮箱" && f.value == "aaaaaaaaaa@163.com");
        assert!(f.is_some(), "无标签的邮箱行应被识别为匿名字段");
        assert_eq!(f.unwrap().kind, FieldKind::Email);
    }

    #[test]
    fn 手机号字段被识别为手机() {
        let p = parse(SAMPLE);
        let f = p.fields.iter().find(|f| f.label == "绑定手机").unwrap();
        assert_eq!(f.kind, FieldKind::Phone);
    }

    #[test]
    fn 备注是普通文本不打码() {
        let p = parse(SAMPLE);
        let f = p.fields.iter().find(|f| f.label == "备注").unwrap();
        assert_eq!(f.kind, FieldKind::Plain);
        assert!(f.value.contains("千川投流"));
    }

    #[test]
    fn 值里有多个冒号时只按第一个切() {
        let p = parse("备注：地址：北京市朝阳区");
        let f = &p.fields[0];
        assert_eq!(f.label, "备注");
        assert_eq!(f.value, "地址：北京市朝阳区");
    }

    #[test]
    fn 空文本不panic() {
        let p = parse("");
        assert!(p.title.is_none());
        assert!(p.fields.is_empty());
    }

    #[test]
    fn 单行无冒号视为标题() {
        let p = parse("某个账号");
        assert_eq!(p.title.as_deref(), Some("某个账号"));
        assert!(p.fields.is_empty());
    }

    #[test]
    fn 首行就带冒号时不设标题() {
        let p = parse("登录密码：abc");
        assert!(p.title.is_none());
        assert_eq!(p.fields.len(), 1);
    }

    #[test]
    fn 原始文本不被修改() {
        let p = parse(SAMPLE);
        // 所有识别出的值都必须是原文的子串（不做任何规范化）
        for f in &p.fields {
            assert!(
                SAMPLE.contains(&f.value),
                "字段值 {:?} 不在原文中，说明解析器改动了内容",
                f.value
            );
        }
    }

    #[test]
    fn 识别不出就保留在_leftover_里() {
        let p = parse(
            "标题\n\n这是一个很长的没有冒号的普通句子，长度超过三十个字符所以不会被当成分组标题。",
        );
        assert!(
            p.leftover.iter().any(|l| l.contains("普通句子")),
            "长句不应被误判为分组标题，应保留原文"
        );
    }
}
