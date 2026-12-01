//! # pm-core
//!
//! 纯逻辑层：卡片模型、粘贴解析、打码、搜索。**没有任何 IO**，
//! 因此可以被桌面端（原生 Rust）、Web 端（WASM）、安卓端（uniffi）直接复用。
//!
//! ## 三个不变量
//!
//! 1. 卡片内容 = 标题 + **逐字保存**的正文；字段是派生数据，不落盘。
//! 2. 解析「宁可少识别，不能认错」；识别不出的内容原样保留。
//! 3. 打码只在渲染时发生，绝不写回存储。

#![deny(unsafe_code)]

pub mod mask;
pub mod model;
pub mod parse;
pub mod search;

pub use mask::mask;
pub use model::{Field, FieldKind, Item, ParsedSection, Role, Space};
pub use parse::{parse, ParsedCard};
pub use search::{initials, normalize, SearchHit, SearchIndex};
