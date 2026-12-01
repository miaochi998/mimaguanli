//! M4 演示：粘贴解析 → 打码 → 搜索 → 加密 → 缓存。
//!
//! 运行：
//! ```bash
//! cargo run -p pm-client-core --example demo
//! ```
//!
//! 不连服务器，纯本地演示核心能力。

use pm_client_core::{cache, ItemPlain, Session, SpaceEnvelope, UnlockBundle};
use pm_core::{mask, parse, Item, Role, SearchIndex};
use pm_crypto::{aad, aead, kdf, wrap, KdfParams, KeyPair};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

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

const SAMPLE_2: &str = "小红书店铺
登录密码：xiaohongshu123
绑定手机：13900001111";

fn main() {
    println!("══════════ ① 粘贴解析 ══════════\n");
    let parsed = parse(SAMPLE);

    println!("标题：{}", parsed.title.as_deref().unwrap_or("（无）"));
    println!(
        "分组：{}",
        parsed
            .sections
            .iter()
            .map(|s| s.title.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    );
    println!("识别出 {} 个字段：\n", parsed.fields.len());

    let mut last_section: Option<&str> = None;
    for f in &parsed.fields {
        let sec = f.section.as_deref();
        if sec != last_section {
            println!("  ── {} ──", sec.unwrap_or("（顶层）"));
            last_section = sec;
        }
        let shown = mask(f.kind, &f.value);
        println!("  {:<16} {:<28} [{}]", f.label, shown, kind_name(f.kind));
    }

    println!("\n══════════ ② 加密前后 ══════════\n");

    let salt = [0x11u8; 16];
    let params = KdfParams {
        m_cost: 8 * 1024,
        t_cost: 1,
        p_cost: 1,
    };
    let mk = kdf::derive_master_key(PASSWORD.as_bytes(), &salt, params).unwrap();
    let enc_key = kdf::derive_enc_key(&mk).unwrap();

    let kp = KeyPair::generate();
    let enc_private_key = aead::seal(&enc_key, aad::privkey(), &kp.secret_bytes()).unwrap();

    let space_id = Uuid::new_v4();
    let user_id = "user-0001";
    let space_key = [0x33u8; 32];
    let enc_space_key = wrap::wrap_space_key(
        &kp.public_bytes(),
        &space_key,
        &aad::wrap(&space_id.to_string(), user_id, 1),
    )
    .unwrap();
    let name_enc = aead::seal(
        &space_key,
        &aad::space(&space_id.to_string()),
        "财务".as_bytes(),
    )
    .unwrap();

    let bundle = UnlockBundle {
        user_id: user_id.to_string(),
        kdf_salt: salt,
        kdf_params: params,
        enc_private_key,
        spaces: vec![SpaceEnvelope {
            id: space_id,
            name_enc,
            role: Role::Write,
            key_version: 1,
            locked: false,
            enc_space_key,
        }],
    };

    let session = Session::unlock(PASSWORD, bundle).expect("解锁失败");
    println!("解锁成功，空间：财务");

    let item_id = Uuid::new_v4();
    let plain = ItemPlain::new(parsed.title.clone().unwrap_or_default(), SAMPLE);

    let json = serde_json::to_vec(&plain).unwrap();
    let blob = session.encrypt_item(space_id, item_id, &plain).unwrap();

    println!("明文 JSON：{} 字节", json.len());
    println!(
        "密文：      {} 字节（多了 version+nonce+tag = 41 字节）",
        blob.len()
    );

    let sample_of_blob = String::from_utf8_lossy(&blob[..blob.len().min(48)]);
    println!("密文前 48 字节：{:?}…", sample_of_blob);
    println!(
        "  含「磐实」？{}    含「登录密码」？{}",
        String::from_utf8_lossy(&blob).contains("磐实"),
        String::from_utf8_lossy(&blob).contains("登录密码")
    );

    let back = session.decrypt_item(space_id, item_id, 1, &blob).unwrap();
    println!("解密还原一致：{}", back == plain);

    println!("\n══════════ ③ 搜索 ══════════\n");

    let items = vec![
        Item {
            id: item_id,
            space_id,
            title: plain.title.clone(),
            raw_text: plain.raw.clone(),
            tags: vec!["银行".into(), "支付宝".into()],
            seq: 10,
        },
        Item {
            id: Uuid::new_v4(),
            space_id,
            title: "小红书店铺".into(),
            raw_text: SAMPLE_2.to_string(),
            tags: vec!["小红书".into()],
            seq: 11,
        },
    ];

    let index = SearchIndex::build(&items);

    for q in ["磐实", "磐实 支付宝", "psxcl", "186", "抖音", "小红书"] {
        let hits = index.search(q);
        let names: Vec<&str> = hits
            .iter()
            .map(|h| items[h.item_pos].title.as_str())
            .collect();
        println!(
            "搜 {:>14} → {} 条  {:?}",
            format!("{:?}", q),
            hits.len(),
            names
        );
    }

    println!("\n══════════ ④ 加密缓存 ══════════\n");

    let data = pm_client_core::CacheData {
        last_seq: 11,
        spaces: vec![pm_client_core::CachedSpace {
            id: space_id.to_string(),
            name: "财务".into(),
            role: "write".into(),
            key_version: 1,
            locked: false,
        }],
        items: vec![],
    };

    let sealed = cache::seal(&data, session.cache_key()).unwrap();
    println!(
        "缓存明文 {} 字节 → 磁盘上 {} 字节密文",
        serde_json::to_vec(&data).unwrap().len(),
        sealed.len()
    );

    let restored = cache::open(&sealed, session.cache_key()).unwrap();
    println!("缓存还原一致：{}", restored == data);

    println!("\n══════════ 完成 ══════════");
}

fn kind_name(k: pm_core::FieldKind) -> &'static str {
    use pm_core::FieldKind::*;
    match k {
        Password => "密码",
        Phone => "手机",
        Email => "邮箱",
        Account => "账号",
        Sensitive => "敏感",
        Plain => "文本",
    }
}
