//! 生成 `tests/vectors.json` —— 三端（桌面原生 / Web WASM / 安卓 uniffi）
//! 必须逐字节一致的加密测试向量。
//!
//! 运行：
//! ```bash
//! cargo run -p pm-crypto --example gen_vectors > crates/pm-crypto/tests/vectors.json
//! ```
//!
//! ⚠️ 只有在**刻意变更算法或参数**时才重新生成，并且必须同步升级所有版本号。
//! 生成的向量是契约：任何一端算不出同样的结果，就是那一端写错了。

use pm_crypto::{aad, aead, kdf, wrap, KdfParams, KeyPair};
use serde_json::json;

fn hex(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

fn main() {
    // ------------------------------------------------------------------
    // 1. KDF 链：主密码 → MK → 各用途子密钥
    // ------------------------------------------------------------------
    let password = b"correct horse battery staple";
    let salt = [0x11u8; pm_crypto::SALT_LEN];
    let params = KdfParams::DEFAULT;

    let mk = kdf::derive_master_key(password, &salt, params).expect("MK 派生失败");
    let auth_key = kdf::derive_auth_key(&mk).expect("auth_key 派生失败");
    let enc_key = kdf::derive_enc_key(&mk).expect("enc_key 派生失败");
    let cache_key = kdf::derive_cache_key(&mk).expect("cache_key 派生失败");

    // ------------------------------------------------------------------
    // 2. 恢复码链
    // ------------------------------------------------------------------
    let recovery_code = [0x22u8; pm_crypto::KEY_LEN];
    let recovery_key = kdf::derive_recovery_key(&recovery_code).expect("recovery_key 派生失败");
    let recovery_proof =
        kdf::derive_recovery_proof(&recovery_key).expect("recovery_proof 派生失败");

    // ------------------------------------------------------------------
    // 3. AEAD 向量（固定 nonce，含中文与空串边界）
    // ------------------------------------------------------------------
    let aead_key = [0x33u8; pm_crypto::KEY_LEN];
    let aead_nonce = [0x44u8; aead::NONCE_LEN];
    let aad_item = aad::item("space-001", "item-001", 1);

    let cases = [
        ("account-number", "999999999999999999".as_bytes().to_vec()),
        ("password", "bbbbbbbbbbbb".as_bytes().to_vec()),
        ("empty", Vec::new()),
        ("chinese", "用于某抖音店铺的千川投流".as_bytes().to_vec()),
    ];

    let aead_vectors: Vec<_> = cases
        .iter()
        .map(|(name, pt)| {
            let sealed = aead::seal_with_nonce(&aead_key, &aead_nonce, &aad_item, pt)
                .expect("AEAD 加密失败");
            json!({
                "name": name,
                "key": hex(&aead_key),
                "nonce": hex(&aead_nonce),
                "aad": hex(&aad_item),
                "plaintext": hex(pt),
                "sealed": hex(&sealed),
            })
        })
        .collect();

    // ------------------------------------------------------------------
    // 4. 空间密钥封装向量
    // ------------------------------------------------------------------
    let recipient_secret = [0x55u8; pm_crypto::KEY_LEN];
    let eph_secret = [0x66u8; pm_crypto::KEY_LEN];
    let wrap_nonce = [0x77u8; aead::NONCE_LEN];
    let space_key = [0x88u8; pm_crypto::KEY_LEN];
    let aad_wrap = aad::wrap("space-001", "user-001", 1);

    let recipient = KeyPair::from_secret_bytes(recipient_secret);
    let eph = KeyPair::from_secret_bytes(eph_secret);

    let blob = wrap::wrap_space_key_with(
        &recipient.public_bytes(),
        &eph,
        &wrap_nonce,
        &space_key,
        &aad_wrap,
    )
    .expect("封装失败");

    let unwrapped = wrap::unwrap_space_key(&recipient, &blob, &aad_wrap).expect("解封装失败");
    assert_eq!(unwrapped, space_key, "封装往返必须一致");

    // ------------------------------------------------------------------
    // 5. AAD 构造向量（三端必须构造出完全相同的字节）
    // ------------------------------------------------------------------
    let aad_vectors = json!({
        "privkey": hex(aad::privkey()),
        "cache": hex(aad::cache()),
        "space": hex(&aad::space("space-001")),
        "item": hex(&aad::item("space-001", "item-001", 2)),
        "wrap": hex(&aad::wrap("space-001", "user-001", 2)),
        "recovery_blob": hex(&aad::recovery_blob("user-001")),
    });

    let doc = json!({
        "version": 1,
        "generated_by": "cargo run -p pm-crypto --example gen_vectors",
        "kdf": {
            "password_hex": hex(password),
            "salt_hex": hex(&salt),
            "params": {"m": params.m_cost, "t": params.t_cost, "p": params.p_cost},
            "master_key": hex(&mk),
            "auth_key": hex(&auth_key),
            "enc_key": hex(&enc_key),
            "cache_key": hex(&cache_key),
        },
        "recovery": {
            "code": hex(&recovery_code),
            "recovery_key": hex(&recovery_key),
            "proof": hex(&recovery_proof),
        },
        "aead": aead_vectors,
        "wrap": {
            "recipient_secret": hex(&recipient_secret),
            "recipient_public": hex(&recipient.public_bytes()),
            "eph_secret": hex(&eph_secret),
            "eph_public": hex(&eph.public_bytes()),
            "nonce": hex(&wrap_nonce),
            "space_key": hex(&space_key),
            "aad": hex(&aad_wrap),
            "blob": hex(&blob),
        },
        "aad": aad_vectors,
    });

    println!(
        "{}",
        serde_json::to_string_pretty(&doc).expect("序列化失败")
    );
}
