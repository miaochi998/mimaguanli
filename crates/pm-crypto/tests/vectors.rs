//! 跨端一致性测试。
//!
//! 本测试读取 `vectors.json`（由 `examples/gen_vectors.rs` 生成），用当前实现
//! 重新计算并逐字节比对。
//!
//! # 为什么这个测试最重要
//!
//! 「两个实现各自自测通过、但互相解不开」是加密项目最致命的失败模式。
//! 桌面端（原生 Rust）、Web 端（WASM）、安卓端（uniffi）跑的是同一份代码，
//! 但编译目标不同。这个测试是唯一能保证「换个平台仍然算得出同样结果」的手段。
//!
//! 任何一端接入时，都必须先跑通这份向量再写界面。

use pm_crypto::{aad, aead, kdf, wrap, KdfParams, KeyPair};
use serde_json::Value;

fn load_vectors() -> Value {
    let raw = include_str!("vectors.json");
    serde_json::from_str(raw).expect("vectors.json 解析失败")
}

fn unhex(s: &str) -> Vec<u8> {
    hex::decode(s).expect("hex 解码失败")
}

fn arr32(s: &str) -> [u8; 32] {
    unhex(s).try_into().expect("期望 32 字节")
}

fn arr24(s: &str) -> [u8; 24] {
    unhex(s).try_into().expect("期望 24 字节")
}

fn arr16(s: &str) -> [u8; 16] {
    unhex(s).try_into().expect("期望 16 字节")
}

#[test]
fn kdf_链条与向量一致() {
    let v = load_vectors();
    let k = &v["kdf"];

    let password = unhex(k["password_hex"].as_str().unwrap());
    let salt = arr16(k["salt_hex"].as_str().unwrap());
    let params = KdfParams {
        m_cost: k["params"]["m"].as_u64().unwrap() as u32,
        t_cost: k["params"]["t"].as_u64().unwrap() as u32,
        p_cost: k["params"]["p"].as_u64().unwrap() as u32,
    };

    let mk = kdf::derive_master_key(&password, &salt, params).expect("MK 派生失败");
    assert_eq!(
        mk.to_vec(),
        unhex(k["master_key"].as_str().unwrap()),
        "MK 不一致"
    );

    assert_eq!(
        kdf::derive_auth_key(&mk).unwrap().to_vec(),
        unhex(k["auth_key"].as_str().unwrap()),
        "auth_key 不一致"
    );
    assert_eq!(
        kdf::derive_enc_key(&mk).unwrap().to_vec(),
        unhex(k["enc_key"].as_str().unwrap()),
        "enc_key 不一致"
    );
    assert_eq!(
        kdf::derive_cache_key(&mk).unwrap().to_vec(),
        unhex(k["cache_key"].as_str().unwrap()),
        "cache_key 不一致"
    );
}

#[test]
fn 恢复码链条与向量一致() {
    let v = load_vectors();
    let r = &v["recovery"];

    let code = arr32(r["code"].as_str().unwrap());
    let recovery_key = kdf::derive_recovery_key(&code).expect("recovery_key 派生失败");

    assert_eq!(
        recovery_key.to_vec(),
        unhex(r["recovery_key"].as_str().unwrap()),
        "recovery_key 不一致"
    );
    assert_eq!(
        kdf::derive_recovery_proof(&recovery_key).unwrap().to_vec(),
        unhex(r["proof"].as_str().unwrap()),
        "recovery_proof 不一致"
    );
}

#[test]
fn aead_向量全部一致() {
    let v = load_vectors();
    let cases = v["aead"].as_array().expect("aead 应为数组");
    assert!(!cases.is_empty());

    for case in cases {
        let name = case["name"].as_str().unwrap();
        let key = arr32(case["key"].as_str().unwrap());
        let nonce = arr24(case["nonce"].as_str().unwrap());
        let aad_bytes = unhex(case["aad"].as_str().unwrap());
        let plaintext = unhex(case["plaintext"].as_str().unwrap());
        let expected = unhex(case["sealed"].as_str().unwrap());

        // 加密结果必须逐字节相同
        let sealed = aead::seal_with_nonce(&key, &nonce, &aad_bytes, &plaintext)
            .unwrap_or_else(|e| panic!("[{name}] 加密失败：{e}"));
        assert_eq!(sealed, expected, "[{name}] 密文与向量不一致");

        // 解密必须还原
        let opened = aead::open(&key, &aad_bytes, &expected)
            .unwrap_or_else(|e| panic!("[{name}] 解密失败：{e}"));
        assert_eq!(opened, plaintext, "[{name}] 明文还原失败");
    }
}

#[test]
fn 封装向量一致() {
    let v = load_vectors();
    let w = &v["wrap"];

    let recipient = KeyPair::from_secret_bytes(arr32(w["recipient_secret"].as_str().unwrap()));
    assert_eq!(
        recipient.public_bytes().to_vec(),
        unhex(w["recipient_public"].as_str().unwrap()),
        "收件人公钥不一致"
    );

    let eph = KeyPair::from_secret_bytes(arr32(w["eph_secret"].as_str().unwrap()));
    assert_eq!(
        eph.public_bytes().to_vec(),
        unhex(w["eph_public"].as_str().unwrap()),
        "临时公钥不一致"
    );

    let nonce = arr24(w["nonce"].as_str().unwrap());
    let space_key = arr32(w["space_key"].as_str().unwrap());
    let aad_bytes = unhex(w["aad"].as_str().unwrap());
    let expected = unhex(w["blob"].as_str().unwrap());

    let blob = wrap::wrap_space_key_with(
        &recipient.public_bytes(),
        &eph,
        &nonce,
        &space_key,
        &aad_bytes,
    )
    .expect("封装失败");

    assert_eq!(blob, expected, "封装 blob 与向量不一致");
    assert_eq!(blob.len(), wrap::WRAP_LEN);

    let got = wrap::unwrap_space_key(&recipient, &expected, &aad_bytes).expect("解封装失败");
    assert_eq!(got, space_key, "解封装结果不一致");
}

#[test]
fn aad_构造与向量一致() {
    let v = load_vectors();
    let a = &v["aad"];

    assert_eq!(
        aad::privkey().to_vec(),
        unhex(a["privkey"].as_str().unwrap()),
        "privkey AAD 不一致"
    );
    assert_eq!(
        aad::cache().to_vec(),
        unhex(a["cache"].as_str().unwrap()),
        "cache AAD 不一致"
    );
    assert_eq!(
        aad::space("space-001"),
        unhex(a["space"].as_str().unwrap()),
        "space AAD 不一致"
    );
    assert_eq!(
        aad::item("space-001", "item-001", 2),
        unhex(a["item"].as_str().unwrap()),
        "item AAD 不一致"
    );
    assert_eq!(
        aad::wrap("space-001", "user-001", 2),
        unhex(a["wrap"].as_str().unwrap()),
        "wrap AAD 不一致"
    );
    assert_eq!(
        aad::recovery_blob("user-001"),
        unhex(a["recovery_blob"].as_str().unwrap()),
        "recovery_blob AAD 不一致"
    );
}
