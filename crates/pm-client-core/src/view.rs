//! 展示模型：把解密后的数据转换成「已打好码」的视图，供 UI 直接渲染。
//!
//! 桌面端（Tauri IPC）与 Web 端（WASM）共用这一套，避免两边各写一份导致
//! 打码规则不一致——那是最容易被忽略的安全漂移。

use pm_core::{mask, Field, FieldKind, Item, ParsedCard};
use serde::Serialize;

use crate::Session;

#[derive(Debug, Serialize)]
pub struct SpaceView {
    pub id: String,
    pub name: String,
    pub role: String,
    pub locked: bool,
}

#[derive(Debug, Serialize)]
pub struct FieldView {
    pub label: String,
    /// 已打码的展示值
    pub masked: String,
    pub kind: String,
}

#[derive(Debug, Serialize)]
pub struct SectionView {
    pub title: Option<String>,
    pub fields: Vec<FieldView>,
}

#[derive(Debug, Serialize)]
pub struct ItemView {
    pub id: String,
    pub space_id: String,
    pub space_name: String,
    pub title: String,
    pub preview: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ItemDetailView {
    pub id: String,
    pub title: String,
    pub space_name: String,
    pub raw_text: String,
    pub sections: Vec<SectionView>,
}

#[derive(Debug, Serialize)]
pub struct SessionInfo {
    pub email: String,
    pub display_name: String,
    pub spaces: Vec<SpaceView>,
    pub item_count: usize,
}

pub fn kind_str(k: FieldKind) -> &'static str {
    match k {
        FieldKind::Password => "password",
        FieldKind::Phone => "phone",
        FieldKind::Email => "email",
        FieldKind::Account => "account",
        FieldKind::Sensitive => "sensitive",
        FieldKind::Plain => "plain",
    }
}

/// 把解析结果转成「分组 + 打码字段」，同时返回字段引用以便 reveal 时定位。
pub fn build_sections(p: &ParsedCard) -> (Vec<SectionView>, Vec<Vec<&Field>>) {
    let mut views = Vec::new();
    let mut refs: Vec<Vec<&Field>> = Vec::new();

    let top: Vec<&Field> = p.fields.iter().filter(|f| f.section.is_none()).collect();
    if !top.is_empty() {
        views.push(SectionView {
            title: None,
            fields: top
                .iter()
                .map(|f| FieldView {
                    label: f.label.clone(),
                    masked: mask(f.kind, &f.value),
                    kind: kind_str(f.kind).to_string(),
                })
                .collect(),
        });
        refs.push(top);
    }

    for s in &p.sections {
        let fs: Vec<&Field> = s.fields.iter().collect();
        views.push(SectionView {
            title: Some(s.title.clone()),
            fields: fs
                .iter()
                .map(|f| FieldView {
                    label: f.label.clone(),
                    masked: mask(f.kind, &f.value),
                    kind: kind_str(f.kind).to_string(),
                })
                .collect(),
        });
        refs.push(fs);
    }

    (views, refs)
}

pub fn space_name(session: &Session, space_id: uuid::Uuid) -> String {
    session
        .spaces()
        .find(|s| s.id == space_id)
        .map(|s| s.name.clone())
        .unwrap_or_default()
}

pub fn item_view(session: &Session, item: &Item) -> ItemView {
    let parsed = item.parsed();

    // 预览：取前两个非 Plain 字段的打码值，让用户不点进去也能认出来
    let mut bits: Vec<String> = Vec::new();
    for f in parsed
        .fields
        .iter()
        .filter(|f| f.kind != FieldKind::Plain)
        .take(2)
    {
        bits.push(format!("{} {}", f.label, mask(f.kind, &f.value)));
    }
    if bits.is_empty() {
        bits.push(
            item.raw_text
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(40)
                .collect(),
        );
    }

    ItemView {
        id: item.id.to_string(),
        space_id: item.space_id.to_string(),
        space_name: space_name(session, item.space_id),
        title: if item.title.is_empty() {
            parsed.title.unwrap_or_else(|| "（无标题）".into())
        } else {
            item.title.clone()
        },
        preview: bits.join(" · "),
        tags: item.tags.clone(),
    }
}

pub fn item_detail(session: &Session, item: &Item) -> ItemDetailView {
    let parsed = item.parsed();
    let (sections, _) = build_sections(&parsed);

    ItemDetailView {
        id: item.id.to_string(),
        title: if item.title.is_empty() {
            parsed.title.unwrap_or_else(|| "（无标题）".into())
        } else {
            item.title.clone()
        },
        space_name: space_name(session, item.space_id),
        raw_text: item.raw_text.clone(),
        sections,
    }
}

pub fn session_info(session: &Session, email: &str, display_name: &str) -> SessionInfo {
    SessionInfo {
        email: email.to_string(),
        display_name: if display_name.is_empty() {
            email.to_string()
        } else {
            display_name.to_string()
        },
        spaces: session
            .spaces()
            .map(|s| SpaceView {
                id: s.id.to_string(),
                name: s.name.clone(),
                role: s.role.as_str().to_string(),
                locked: s.locked,
            })
            .collect(),
        item_count: session.items().len(),
    }
}
