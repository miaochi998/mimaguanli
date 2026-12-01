//! M3 验收：空间、成员、卡片、增量同步、密钥轮换。

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;

#[tokio::test]
async fn 创建空间后出现在列表与_me_中() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;

    let (status, list) = send(&app.router, get_with_token("/api/v1/spaces", Some(&token))).await;
    assert_eq!(status, StatusCode::OK);
    let arr = list["spaces"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["id"], space_id);
    assert_eq!(arr[0]["role"], "write");

    let (_, me) = send(&app.router, get_with_token("/api/v1/auth/me", Some(&token))).await;
    assert_eq!(me["spaces"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn 管理员创建成员并被授权后能看到空间() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;

    let member_id = create_member(&app, &token, "002", "li@bonnei.com").await;

    // 授权
    let body = json!({
        "user_id": member_id,
        "role": "write",
        "enc_space_key": b64(&[0x61u8; 105]),
        "key_version": 1,
    });
    let (status, resp) = send(
        &app.router,
        post_auth(&format!("/api/v1/spaces/{space_id}/members"), &body, &token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "授权失败：{resp}");

    // 成员登录后应能看到该空间
    let (status, login) = send(
        &app.router,
        post_login(&login_body_for(
            "li@bonnei.com",
            &MEMBER_PASSWORD,
            "desktop",
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "成员登录失败：{login}");
    assert_eq!(login["spaces"].as_array().unwrap().len(), 1);
    assert_eq!(login["spaces"][0]["id"], space_id);
}

#[tokio::test]
async fn 卡片创建后可被同空间成员同步到() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;
    let member_id = create_member(&app, &token, "002", "li@bonnei.com").await;

    send(
        &app.router,
        post_auth(
            &format!("/api/v1/spaces/{space_id}/members"),
            &json!({"user_id": member_id, "role": "write",
                    "enc_space_key": b64(&[0x61u8; 105]), "key_version": 1}),
            &token,
        ),
    )
    .await;

    let (item_id, seq) = create_item(&app, &token, &space_id, "加密后的卡片内容A").await;

    let (_, member_login) = send(
        &app.router,
        post_login(&login_body_for(
            "li@bonnei.com",
            &MEMBER_PASSWORD,
            "desktop",
        )),
    )
    .await;
    let member_token = member_login["token"].as_str().unwrap();

    let (status, sync) = send(
        &app.router,
        get_with_token("/api/v1/sync/changes?since=0", Some(member_token)),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "同步失败：{sync}");
    let items = sync["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "成员应拉到一张卡片");
    assert_eq!(items[0]["id"], item_id);
    assert_eq!(items[0]["seq"], seq);
    assert!(sync["next_seq"].as_i64().unwrap() >= seq);
    assert_eq!(sync["has_more"], false);
}

#[tokio::test]
async fn 乐观锁冲突返回_409_并带回服务端版本() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;
    let (item_id, first_seq) = create_item(&app, &token, &space_id, "版本1").await;

    // 第一次更新成功
    let (status, _) = send(
        &app.router,
        put_json(
            &format!("/api/v1/items/{item_id}"),
            &json!({"blob_enc": b64(b"version-2"), "key_version": 1, "base_seq": first_seq}),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 用过期 base_seq 再改：应冲突
    let (status, resp) = send(
        &app.router,
        put_json(
            &format!("/api/v1/items/{item_id}"),
            &json!({"blob_enc": b64(b"version-3"), "key_version": 1, "base_seq": first_seq}),
            &token,
        ),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "冲突走 200 + error 体");
    assert_eq!(resp["error"]["code"], "conflict");
    assert!(resp["error"]["server_seq"].as_i64().unwrap() > first_seq);
    assert!(
        resp["error"]["server_blob_enc"].is_string(),
        "应带回服务端版本供用户对比"
    );
}

#[tokio::test]
async fn 删除卡片后同步返回墓碑() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;
    let (item_id, _) = create_item(&app, &token, &space_id, "将被删除").await;

    let (status, _) = send(
        &app.router,
        delete_with_token(&format!("/api/v1/items/{item_id}"), &token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (_, sync) = send(
        &app.router,
        get_with_token("/api/v1/sync/changes?since=0", Some(&token)),
    )
    .await;

    assert_eq!(
        sync["items"].as_array().unwrap().len(),
        0,
        "已删除的卡片不应再出现"
    );
    let tombs = sync["tombstones"].as_array().unwrap();
    assert_eq!(tombs.len(), 1);
    assert_eq!(tombs[0]["id"], item_id);
}

#[tokio::test]
async fn 撤权后成员同步收到自己的撤销记录且拿不到卡片() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;
    let member_id = create_member(&app, &token, "002", "li@bonnei.com").await;

    send(
        &app.router,
        post_auth(
            &format!("/api/v1/spaces/{space_id}/members"),
            &json!({"user_id": member_id, "role": "write",
                    "enc_space_key": b64(&[0x61u8; 105]), "key_version": 1}),
            &token,
        ),
    )
    .await;

    create_item(&app, &token, &space_id, "撤权前的卡片").await;

    let (_, member_login) = send(
        &app.router,
        post_login(&login_body_for(
            "li@bonnei.com",
            &MEMBER_PASSWORD,
            "desktop",
        )),
    )
    .await;
    let member_token = member_login["token"].as_str().unwrap().to_string();

    // 撤权前能看到
    let (_, before) = send(
        &app.router,
        get_with_token("/api/v1/sync/changes?since=0", Some(&member_token)),
    )
    .await;
    assert_eq!(before["items"].as_array().unwrap().len(), 1);

    // 撤权
    let (status, resp) = send(
        &app.router,
        delete_with_token(
            &format!("/api/v1/spaces/{space_id}/members/{member_id}"),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "撤权失败：{resp}");
    assert!(
        resp["warning"].as_str().unwrap().contains("轮换"),
        "必须提示继续执行轮换"
    );

    // 撤权后：拿不到卡片，但能拿到自己的撤销记录
    let (_, after) = send(
        &app.router,
        get_with_token("/api/v1/sync/changes?since=0", Some(&member_token)),
    )
    .await;
    assert_eq!(
        after["items"].as_array().unwrap().len(),
        0,
        "撤权后不应再拿到卡片"
    );

    let members = after["members"].as_array().unwrap();
    let mine = members
        .iter()
        .find(|m| m["user_id"] == member_id.as_str())
        .expect("必须返回自己被撤销的记录，否则客户端无法清理本地明文");
    assert!(mine["revoked_at"].is_string());
}

#[tokio::test]
async fn 轮换_有卡片未重加密时拒绝提交() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;
    create_item(&app, &token, &space_id, "旧密钥加密的卡片").await;

    // 开始轮换
    let (status, begin) = send(
        &app.router,
        post_auth(
            &format!("/api/v1/spaces/{space_id}/rotate/begin"),
            &json!({"new_key_version": 2}),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "开始轮换失败：{begin}");
    let rid = begin["rotate_id"].as_str().unwrap().to_string();

    // 轮换中禁止写入
    let body = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "space_id": space_id,
        "blob_enc": b64("轮换中不该能写".as_bytes()),
        "key_version": 1,
    });
    let (status, resp) = send(&app.router, post_auth("/api/v1/items", &body, &token)).await;
    assert_eq!(status, StatusCode::LOCKED, "轮换期间必须拒绝写入：{resp}");

    // 还没重加密就提交：必须拒绝
    let (status, resp) = send(
        &app.router,
        post_auth(
            &format!("/api/v1/spaces/{space_id}/rotate/{rid}/commit"),
            &json!({}),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "未完成重加密不能提交：{resp}");
}

#[tokio::test]
async fn 轮换_完整流程成功() {
    let (app, _) = setup().await;
    let (_, login) = send(&app.router, post_login(&login_body())).await;
    let token = login["token"].as_str().unwrap().to_string();
    // 管理员自己的 user_id —— 轮换必须给每个真实成员重新封装密钥
    let admin_id = login["user"]["id"].as_str().unwrap().to_string();

    let space_id = create_space(&app, &token, "财务").await;
    let (item_id, _) = create_item(&app, &token, &space_id, "旧密钥加密的卡片").await;

    let (_, begin) = send(
        &app.router,
        post_auth(
            &format!("/api/v1/spaces/{space_id}/rotate/begin"),
            &json!({"new_key_version": 2}),
            &token,
        ),
    )
    .await;
    let rid = begin["rotate_id"].as_str().unwrap().to_string();

    // 提交重新加密后的卡片
    let (status, resp) = send(
        &app.router,
        post_auth(
            &format!("/api/v1/spaces/{space_id}/rotate/{rid}/items"),
            &json!({"items": [{"id": item_id, "blob_enc": b64("新密钥加密的卡片".as_bytes())}]}),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "重加密提交失败：{resp}");
    assert_eq!(resp["updated"], 1);

    // 重新分发密钥
    let (status, resp) = send(
        &app.router,
        post_auth(
            &format!("/api/v1/spaces/{space_id}/rotate/{rid}/members"),
            &json!({"members": [{"user_id": admin_id, "enc_space_key": b64(&[0x62u8; 105])}]}),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "密钥重分发失败：{resp}");

    // 提交
    let (status, resp) = send(
        &app.router,
        post_auth(
            &format!("/api/v1/spaces/{space_id}/rotate/{rid}/commit"),
            &json!({}),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "轮换提交失败：{resp}");
    assert_eq!(resp["key_version"], 2);

    // 轮换后空间解锁
    let (_, list) = send(&app.router, get_with_token("/api/v1/spaces", Some(&token))).await;
    assert_eq!(list["spaces"][0]["locked"], false);
    assert_eq!(list["spaces"][0]["key_version"], 2);
}

#[tokio::test]
async fn 普通成员不能创建空间() {
    let (app, token) = setup_logged_in().await;
    create_member(&app, &token, "002", "li@bonnei.com").await;

    let (_, member_login) = send(
        &app.router,
        post_login(&login_body_for(
            "li@bonnei.com",
            &MEMBER_PASSWORD,
            "desktop",
        )),
    )
    .await;
    let member_token = member_login["token"].as_str().unwrap();

    let body = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "name_enc": b64("越权空间".as_bytes()),
        "key_version": 1,
        "enc_space_key": b64(&[0x51u8; 105]),
    });
    let (status, _) = send(
        &app.router,
        post_auth("/api/v1/spaces", &body, member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "只有管理员能创建空间");
}

#[tokio::test]
async fn web_端被服务端拒绝执行高危操作() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;

    // 以 web 身份登录
    let (_, web_login) = send(
        &app.router,
        post_login(&login_body_for("zhang@bonnei.com", &PASSWORD_BYTES, "web")),
    )
    .await;
    let web_token = web_login["token"].as_str().unwrap();

    // Web 端可以看
    let (status, _) = send(
        &app.router,
        get_with_token("/api/v1/spaces", Some(web_token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "Web 端应可读");

    // 但删除空间必须被服务端拒绝
    let (status, resp) = send(
        &app.router,
        delete_with_token(&format!("/api/v1/spaces/{space_id}"), web_token),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "Web 端高危操作必须由服务端拒绝，而不是靠前端隐藏：{resp}"
    );
}

#[tokio::test]
async fn 非成员无法读取他空间的卡片历史() {
    let (app, token) = setup_logged_in().await;
    let space_id = create_space(&app, &token, "财务").await;
    let (item_id, seq) = create_item(&app, &token, &space_id, "机密").await;

    // 更新一次以产生历史
    send(
        &app.router,
        put_json(
            &format!("/api/v1/items/{item_id}"),
            &json!({"blob_enc": b64(b"version-2"), "key_version": 1, "base_seq": seq}),
            &token,
        ),
    )
    .await;

    create_member(&app, &token, "002", "li@bonnei.com").await;
    let (_, member_login) = send(
        &app.router,
        post_login(&login_body_for(
            "li@bonnei.com",
            &MEMBER_PASSWORD,
            "desktop",
        )),
    )
    .await;
    let member_token = member_login["token"].as_str().unwrap();

    let (status, _) = send(
        &app.router,
        get_with_token(
            &format!("/api/v1/items/{item_id}/history"),
            Some(member_token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "非成员不应能读历史");
}
