//! 本地搜索。
//!
//! # 为什么不用 SQLite FTS5
//!
//! FTS5 的默认分词器对中文不友好（整句当一个 token）。而我们只有几千条数据，
//! 全量解密进内存后做 substring 匹配是毫秒级的，简单到几乎不会出错。
//!
//! # 归一化
//!
//! 存储保留原文，**只在索引用一份归一化副本**：小写、全角转半角、压缩空白。
//! 这样用户输「ZHAO」「ｚｈａｏ」「 zhao 」都能命中。

use crate::model::Item;

/// 一条搜索结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// 在传入的 items 切片中的下标。
    pub item_pos: usize,
    /// 相关度分数，越大越靠前。
    pub score: u32,
}

struct Entry {
    item_pos: usize,
    title_norm: String,
    title_init: String,
    body_norm: String,
    body_init: String,
}

/// 搜索索引。构建一次，后续查询只读。
pub struct SearchIndex {
    entries: Vec<Entry>,
}

impl SearchIndex {
    /// 从卡片列表构建索引。
    pub fn build(items: &[Item]) -> Self {
        let entries = items
            .iter()
            .enumerate()
            .map(|(pos, item)| {
                let parsed = item.parsed();

                // 标题：卡片标题 + 正文首行
                let mut title_src = item.title.clone();
                if let Some(t) = &parsed.title {
                    if !title_src.contains(t.as_str()) {
                        title_src.push(' ');
                        title_src.push_str(t);
                    }
                }

                // 正文：所有字段的标签与值 + 未识别的行 + 标签
                let mut body_src = String::new();
                for f in &parsed.fields {
                    body_src.push_str(&f.label);
                    body_src.push(' ');
                    body_src.push_str(&f.value);
                    body_src.push(' ');
                }
                for l in &parsed.leftover {
                    body_src.push_str(l);
                    body_src.push(' ');
                }
                for t in &item.tags {
                    body_src.push_str(t);
                    body_src.push(' ');
                }
                // 原始正文也进索引：防止解析器漏掉的内容搜不到
                body_src.push_str(&item.raw_text);

                Entry {
                    item_pos: pos,
                    title_norm: normalize(&title_src),
                    title_init: initials(&title_src),
                    body_norm: normalize(&body_src),
                    body_init: initials(&body_src),
                }
            })
            .collect();

        Self { entries }
    }

    /// 搜索。空格分隔的多个词之间是 AND 关系。
    pub fn search(&self, query: &str) -> Vec<SearchHit> {
        let terms: Vec<String> = query.split_whitespace().map(normalize).collect();
        let terms: Vec<String> = terms.into_iter().filter(|t| !t.is_empty()).collect();

        if terms.is_empty() {
            return Vec::new();
        }

        let mut hits = Vec::new();

        for e in &self.entries {
            let mut score = 0u32;
            let mut all_matched = true;

            for term in &terms {
                let in_title = e.title_norm.contains(term) || e.title_init.contains(term);
                let in_body = e.body_norm.contains(term) || e.body_init.contains(term);

                if !in_title && !in_body {
                    all_matched = false;
                    break;
                }

                score += if in_title { 100 } else { 10 };
            }

            if all_matched {
                hits.push(SearchHit {
                    item_pos: e.item_pos,
                    score,
                });
            }
        }

        // 分数高的在前；同分时保持原顺序（调用方通常已按更新时间排序）
        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.item_pos.cmp(&b.item_pos)));
        hits
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 归一化：小写 + 全角转半角 + 压缩空白。
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;

    for ch in s.chars() {
        let c = match ch {
            // 全角 ASCII → 半角
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            // 全角空格
            '\u{3000}' => ' ',
            other => other,
        };

        for lower in c.to_lowercase() {
            if lower.is_whitespace() {
                if !prev_space && !out.is_empty() {
                    out.push(' ');
                    prev_space = true;
                }
            } else {
                out.push(lower);
                prev_space = false;
            }
        }
    }

    out.trim_end().to_string()
}

/// 拼音首字母串。非中文字符保留原字符（小写）。
///
/// 例：`磐实新材料` → `psxcl`
pub fn initials(s: &str) -> String {
    use pinyin::ToPinyin;

    let mut out = String::new();
    for ch in s.chars() {
        match ch.to_pinyin() {
            Some(p) => {
                if let Some(first) = p.plain().chars().next() {
                    out.push(first);
                }
            }
            None => {
                if ch.is_alphanumeric() {
                    for c in ch.to_lowercase() {
                        out.push(c);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn item(title: &str, raw: &str, tags: &[&str]) -> Item {
        Item {
            id: Uuid::new_v4(),
            space_id: Uuid::new_v4(),
            title: title.to_string(),
            raw_text: raw.to_string(),
            tags: tags.iter().map(|s| s.to_string()).collect(),
            seq: 1,
        }
    }

    fn sample_items() -> Vec<Item> {
        vec![
            item(
                "磐实新材料支付宝",
                "磐实新材料支付宝、网商银行\n\n账户名称:濮阳某某新材料有限公司\n账户号码:999999999999999999\n登录密码：bbbbbbbbbbbb",
                &["银行"],
            ),
            item(
                "AA抖音号资料",
                "AA抖音号资料\n抖音ID：54654\n绑定手机：18562356986",
                &["抖音", "投流"],
            ),
            item(
                "小红书店铺",
                "小红书店铺\n登录密码：xiaohongshu123",
                &["小红书"],
            ),
        ]
    }

    #[test]
    fn 归一化处理全角与大小写() {
        assert_eq!(normalize("ＡＢＣ　１２３"), "abc 123");
        assert_eq!(normalize("  Hello   World  "), "hello world");
    }

    #[test]
    fn 拼音首字母() {
        assert_eq!(initials("磐实新材料"), "psxcl");
        assert_eq!(initials("抖音"), "dy");
    }

    #[test]
    fn 中文子串搜索() {
        let items = sample_items();
        let idx = SearchIndex::build(&items);

        let hits = idx.search("磐实");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_pos, 0);
    }

    #[test]
    fn 多词_and_关系() {
        let items = sample_items();
        let idx = SearchIndex::build(&items);

        // 两个词都在同一张卡里
        let hits = idx.search("磐实 支付宝");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_pos, 0);

        // 一个词在卡 1、一个词在卡 2 → 不应命中任何卡
        let hits = idx.search("磐实 抖音");
        assert!(hits.is_empty(), "AND 语义被破坏");
    }

    #[test]
    fn 拼音首字母搜索() {
        let items = sample_items();
        let idx = SearchIndex::build(&items);

        let hits = idx.search("psxcl");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_pos, 0);
    }

    #[test]
    fn 字段值也能搜到() {
        let items = sample_items();
        let idx = SearchIndex::build(&items);

        let hits = idx.search("18562356986");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_pos, 1);
    }

    #[test]
    fn 标签参与搜索() {
        let items = sample_items();
        let idx = SearchIndex::build(&items);

        let hits = idx.search("投流");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_pos, 1);
    }

    #[test]
    fn 标题命中排在正文命中前面() {
        let items = sample_items();
        let idx = SearchIndex::build(&items);

        // "小红书" 出现在标题里
        let hits = idx.search("小红书");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].item_pos, 2);
    }

    #[test]
    fn 空查询返回空结果() {
        let items = sample_items();
        let idx = SearchIndex::build(&items);
        assert!(idx.search("").is_empty());
        assert!(idx.search("   ").is_empty());
    }

    #[test]
    fn 大小写不敏感() {
        let items = sample_items();
        let idx = SearchIndex::build(&items);

        assert_eq!(idx.search("XIAOHONGSHU").len(), 1);
        assert_eq!(idx.search("xiaohongshu").len(), 1);
    }
}
