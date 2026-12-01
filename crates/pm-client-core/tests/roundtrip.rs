//! M4 验收：解锁 → 解密 → 加密 → 同步合并 → 缓存往返。
//!
//! 这里不涉及网络：把「服务器会返回的 JSON」直接构造成 `SyncBatch`。

use pm_client_core::{cache, ItemPlain, Session, SpaceEnvelope, SyncBatch, UnlockBundle};
use pm_core::Role;
use pm_crypto::{aad, aead, kdf, wrap, KdfParams, KeyPair};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";
const USER_ID: &str = "user-0001";

/// 小参数加速测试（生产用 64 MiB / 3 轮）。
fn fast_params() -> KdfParams {
    KdfParams {
        m_cost: 8 * 1024,
        t_cost: 1,
        p_cost: 1,
    }
}

struct Fixture {
    session: Session,
    space_id: Uuid,
}

fn setup() -> Fixture {
    let salt = [0x11u8; 16];
    let params = fast_params();

    let mk = kdf::derive_master_key(PASSWORD.as_bytes(), &salt, params).unwrap();
    let enc_key = kdf::derive_enc_key(&mk).unwrap();
    let kp = KeyPair::generate();
    let enc_private_key = aead::seal(&enc_key, aad::privkey(), &kp.secret_bytes()).unwrap();

    let space_id = Uuid::new_v4();
    let space_key = [0x33u8; 32];
    let enc_space_key = wrap::wrap_space_key(
        &kp.public_bytes(),
        &space_key,
        &aad::wrap(&space_id.to_string(), USER_ID, 1),
    )
    .unwrap();

    let name_enc = aead::seal(
        &space_key,
        &aad::space(&space_id.to_string()),
        "财务".as_bytes(),
    )
    .unwrap();

    let bundle = UnlockBundle {
        user_id: USER_ID.to_string(),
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

    Fixture { session, space_id }
}

#[test]
fn 解锁后能解出空间名() {
    let f = setup();
    let names: Vec<&str> = f.session.spaces().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["财务"]);
}

#[test]
fn 卡片加密解密往返() {
    let f = setup();
    let item_id = Uuid::new_v4();
    let plain = ItemPlain::new(
        "磐实新材料支付宝",
        "账户名称:濮阳某某\n登录密码：bbbbbbbbbbbb",
    );

    let blob = f.session.encrypt_item(f.space_id, item_id, &plain).unwrap();

    let back = f
        .session
        .decrypt_item(f.space_id, item_id, 1, &blob)
        .unwrap();

    assert_eq!(plain, back);
}

#[test]
fn 密文里不含明文() {
    let f = setup();
    let item_id = Uuid::new_v4();
    let plain = ItemPlain::new("磐实新材料支付宝", "登录密码：bbbbbbbbbbbb");
    let blob = f.session.encrypt_item(f.space_id, item_id, &plain).unwrap();

    let text = String::from_utf8_lossy(&blob);
    assert!(!text.contains("磐实"), "密文中泄露了标题");
    assert!(!text.contains("登录密码"), "密文中泄露了字段名");
}

#[test]
fn 换一张卡片就解不开_aad_生效() {
    let f = setup();
    let id_a = Uuid::new_v4();
    let id_b = Uuid::new_v4();

    let blob = f
        .session
        .encrypt_item(f.space_id, id_a, &ItemPlain::new("A", "内容A"))
        .unwrap();

    // 用另一个 item_id 解：AAD 不匹配必须失败
    let r = f.session.decrypt_item(f.space_id, id_b, 1, &blob);
    assert!(r.is_err(), "AAD 未生效：把卡片 A 的密文当成卡片 B 也能解开");
}

#[test]
fn 同步能把新卡片合进内存() {
    let f = setup();
    let item_id = Uuid::new_v4();

    let plain = ItemPlain::new("抖音号", "登录密码：555555555555");
    let blob = f.session.encrypt_item(f.space_id, item_id, &plain).unwrap();

    let batch = SyncBatch {
        items: vec![pm_client_core::vault::SyncItem {
            id: item_id.to_string(),
            space_id: f.space_id.to_string(),
            blob_enc: pm_client_core::vault::b64_encode(&blob),
            key_version: 1,
            seq: 10,
        }],
        tombstones: vec![],
        spaces: vec![],
        members: vec![],
        next_seq: 10,
        has_more: false,
    };

    let mut session = f.session;
    session.apply_sync(batch).unwrap();

    assert_eq!(session.items().len(), 1);
    assert_eq!(session.items()[0].title, "抖音号");
    assert_eq!(session.last_seq(), 10);
}

#[test]
fn 墓碑会删除本地卡片() {
    let f = setup();
    let item_id = Uuid::new_v4();
    let plain = ItemPlain::new("待删", "内容");
    let blob = f.session.encrypt_item(f.space_id, item_id, &plain).unwrap();

    let mut session = f.session;

    session
        .apply_sync(SyncBatch {
            items: vec![pm_client_core::vault::SyncItem {
                id: item_id.to_string(),
                space_id: f.space_id.to_string(),
                blob_enc: pm_client_core::vault::b64_encode(&blob),
                key_version: 1,
                seq: 10,
            }],
            tombstones: vec![],
            spaces: vec![],
            members: vec![],
            next_seq: 10,
            has_more: false,
        })
        .unwrap();
    assert_eq!(session.items().len(), 1);

    session
        .apply_sync(SyncBatch {
            items: vec![],
            tombstones: vec![pm_client_core::vault::SyncTombstone {
                id: item_id.to_string(),
                space_id: f.space_id.to_string(),
                deleted_seq: 11,
            }],
            spaces: vec![],
            members: vec![],
            next_seq: 11,
            has_more: false,
        })
        .unwrap();

    assert_eq!(session.items().len(), 0, "墓碑应删除本地卡片");
}

#[test]
fn 自己被撤权后立即清空该空间明文() {
    let f = setup();
    let item_id = Uuid::new_v4();
    let blob = f
        .session
        .encrypt_item(f.space_id, item_id, &ItemPlain::new("机密", "内容"))
        .unwrap();

    let mut session = f.session;

    session
        .apply_sync(SyncBatch {
            items: vec![pm_client_core::vault::SyncItem {
                id: item_id.to_string(),
                space_id: f.space_id.to_string(),
                blob_enc: pm_client_core::vault::b64_encode(&blob),
                key_version: 1,
                seq: 10,
            }],
            tombstones: vec![],
            spaces: vec![],
            members: vec![],
            next_seq: 10,
            has_more: false,
        })
        .unwrap();
    assert_eq!(session.items().len(), 1);

    // 服务器告知：你被撤权了
    session
        .apply_sync(SyncBatch {
            items: vec![],
            tombstones: vec![],
            spaces: vec![],
            members: vec![pm_client_core::vault::SyncMember {
                space_id: f.space_id.to_string(),
                user_id: USER_ID.to_string(),
                role: "write".to_string(),
                enc_space_key: pm_client_core::vault::b64_encode(&[0u8; 105]),
                key_version: 1,
                revoked_at: Some("2026-12-01T00:00:00Z".to_string()),
                seq: 20,
            }],
            next_seq: 20,
            has_more: false,
        })
        .unwrap();

    assert_eq!(session.items().len(), 0, "被撤权后必须立刻丢弃本地明文");
    assert_eq!(session.spaces().count(), 0, "空间密钥也必须丢弃");
}

#[test]
fn 缓存往返且不含明文() {
    let f = setup();
    let item_id = Uuid::new_v4();
    let blob = f
        .session
        .encrypt_item(
            f.space_id,
            item_id,
            &ItemPlain::new("磐实新材料支付宝", "登录密码：bbbbbbbbbbbb"),
        )
        .unwrap();

    let mut session = f.session;
    session
        .apply_sync(SyncBatch {
            items: vec![pm_client_core::vault::SyncItem {
                id: item_id.to_string(),
                space_id: f.space_id.to_string(),
                blob_enc: pm_client_core::vault::b64_encode(&blob),
                key_version: 1,
                seq: 10,
            }],
            tombstones: vec![],
            spaces: vec![],
            members: vec![],
            next_seq: 10,
            has_more: false,
        })
        .unwrap();

    let data = session.export_cache();
    assert_eq!(data.items.len(), 1);

    let sealed = cache::seal(&data, session.cache_key()).unwrap();
    let text = String::from_utf8_lossy(&sealed);
    assert!(!text.contains("磐实"), "缓存密文泄露了标题");
    assert!(!text.contains("登录密码"), "缓存密文泄露了字段名");

    let back = cache::open(&sealed, session.cache_key()).unwrap();
    assert_eq!(data, back);
}

#[test]
fn 错误主密码解不开() {
    let salt = [0x11u8; 16];
    let params = fast_params();
    let mk = kdf::derive_master_key(PASSWORD.as_bytes(), &salt, params).unwrap();
    let enc_key = kdf::derive_enc_key(&mk).unwrap();
    let kp = KeyPair::generate();
    let enc_private_key = aead::seal(&enc_key, aad::privkey(), &kp.secret_bytes()).unwrap();

    let bundle = UnlockBundle {
        user_id: USER_ID.to_string(),
        kdf_salt: salt,
        kdf_params: params,
        enc_private_key,
        spaces: vec![],
    };

    let r = Session::unlock("wrong password", bundle);
    assert!(r.is_err(), "错误密码必须解不开");
}

#[test]
fn 拿到别人的空间密钥封装也解不开() {
    let salt = [0x11u8; 16];
    let params = fast_params();
    let mk = kdf::derive_master_key(PASSWORD.as_bytes(), &salt, params).unwrap();
    let enc_key = kdf::derive_enc_key(&mk).unwrap();

    let me = KeyPair::generate();
    let other = KeyPair::generate();
    let enc_private_key = aead::seal(&enc_key, aad::privkey(), &me.secret_bytes()).unwrap();

    let space_id = Uuid::new_v4();
    // 用别人的公钥封装
    let enc_space_key = wrap::wrap_space_key(
        &other.public_bytes(),
        &[0x33u8; 32],
        &aad::wrap(&space_id.to_string(), USER_ID, 1),
    )
    .unwrap();

    let bundle = UnlockBundle {
        user_id: USER_ID.to_string(),
        kdf_salt: salt,
        kdf_params: params,
        enc_private_key,
        spaces: vec![SpaceEnvelope {
            id: space_id,
            name_enc: vec![],
            role: Role::Write,
            key_version: 1,
            locked: false,
            enc_space_key,
        }],
    };

    assert!(
        Session::unlock(PASSWORD, bundle).is_err(),
        "他人的密钥封装必须解不开"
    );
}

#[test]
fn 空间密钥确实参与了卡片加密() {
    let f = setup();
    let item_id = Uuid::new_v4();
    let plain = ItemPlain::new("t", "r");
    let blob = f.session.encrypt_item(f.space_id, item_id, &plain).unwrap();

    // 用错误的 key_version 解（AAD 里带版本）
    let r = f.session.decrypt_item(f.space_id, item_id, 2, &blob);
    assert!(r.is_err(), "key_version 未参与 AAD");
}
