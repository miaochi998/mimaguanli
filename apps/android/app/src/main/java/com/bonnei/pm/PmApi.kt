package com.bonnei.pm

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import uniffi.pm_mobile.MobileVault
import uniffi.pm_mobile.deriveAuthKey
import java.util.concurrent.TimeUnit

/**
 * 网络 + 会话。
 *
 * 密钥只在 Rust（MobileVault）里，Kotlin 侧拿到的都是已打码的展示模型。
 */
object PmApi {

    private val JSON = "application/json; charset=utf-8".toMediaType()

    private val http = OkHttpClient.Builder()
        .connectTimeout(20, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .build()

    var base: String = "https://app.bonnei.com"
    private var token: String = ""

    /** 当前会话；null 表示未解锁 */
    var vault: MobileVault? = null
        private set

    var email: String = ""
        private set
    var displayName: String = ""
        private set

    // ---- 底层请求 ----

    private fun url(path: String) = "${base.trimEnd('/')}/api/v1$path"

    private fun call(method: String, path: String, body: JSONObject? = null): JSONObject {
        val builder = Request.Builder().url(url(path))
        if (token.isNotEmpty()) builder.header("Authorization", "Bearer $token")

        when (method) {
            "GET" -> builder.get()
            else -> builder.method(
                method,
                (body ?: JSONObject()).toString().toRequestBody(JSON),
            )
        }

        http.newCall(builder.build()).execute().use { resp ->
            val text = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                var msg = text
                runCatching { msg = JSONObject(text).getJSONObject("error").getString("message") }
                throw RuntimeException("$msg（HTTP ${resp.code}）")
            }
            return if (text.isBlank()) JSONObject() else JSONObject(text)
        }
    }

    // ---- 登录 ----

    /**
     * 登录并解锁。Argon2id 在 IO 线程执行，期间 UI 显示「正在解锁」。
     */
    suspend fun login(emailIn: String, password: String): JSONObject = withContext(Dispatchers.IO) {
        token = ""
        vault?.close()
        vault = null

        val email = emailIn.trim().lowercase()

        val pre = call("POST", "/auth/prelogin", JSONObject().put("email", email))
        val salt = pre.getString("kdf_salt")
        val params = pre.getJSONObject("kdf_params")

        // 一次 Argon2id，产出 auth_key
        val authKey = deriveAuthKey(
            password,
            salt,
            params.getInt("m").toUInt(),
            params.getInt("t").toUInt(),
            params.getInt("p").toUInt(),
        )

        val device = JSONObject()
            .put("name", "${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}")
            .put("os", "android ${android.os.Build.VERSION.RELEASE}")
            .put("device_type", "android")

        val login = call(
            "POST",
            "/auth/login",
            JSONObject()
                .put("email", email)
                .put("auth_key", authKey)
                .put("device", device),
        )

        token = login.getString("token")
        val user = login.getJSONObject("user")

        // 构造解锁包（与桌面/Web 完全一致）
        val bundle = JSONObject()
            .put("user_id", user.getString("id"))
            .put("kdf_salt", salt)
            .put("kdf_params", params)
            .put("enc_private_key", user.getString("enc_private_key"))
            .put("spaces", login.getJSONArray("spaces"))

        val v = MobileVault.unlock(password, bundle.toString())
        v.setIdentity(email, user.optString("display_name", email))

        this@PmApi.email = email
        this@PmApi.displayName = user.optString("display_name", email)
        vault = v

        syncAll()

        JSONObject(v.sessionInfo())
    }

    /** 拉取全部增量，直到 has_more = false。 */
    private fun syncAll() {
        val v = vault ?: return
        repeat(200) {
            val since = v.lastSeq()
            val batch = call("GET", "/sync/changes?since=$since&limit=200")
            v.applySync(batch.toString())
            if (!batch.optBoolean("has_more", false)) return
        }
    }

    suspend fun sync() = withContext(Dispatchers.IO) { syncAll() }

    suspend fun search(query: String, spaceId: String?): String = withContext(Dispatchers.IO) {
        vault?.search(query, spaceId) ?: "[]"
    }

    suspend fun detail(id: String): String = withContext(Dispatchers.IO) {
        vault?.detail(id) ?: ""
    }

    /** 取字段明文；同时上报审计。 */
    suspend fun reveal(itemId: String, sectionIdx: Int, fieldIdx: Int): String =
        withContext(Dispatchers.IO) {
            val v = vault ?: throw RuntimeException("未解锁")
            val plain = v.reveal(itemId, sectionIdx.toUInt(), fieldIdx.toUInt())
            runCatching {
                call(
                    "POST",
                    "/audit/report",
                    JSONObject().put("action", "view.secret").put("item_id", itemId),
                )
            }
            plain
        }

    suspend fun createItem(spaceId: String, title: String, rawText: String): Unit =
        withContext(Dispatchers.IO) {
            val v = vault ?: throw RuntimeException("未解锁")
            val itemId = java.util.UUID.randomUUID().toString()
            val blob = v.encryptItem(spaceId, itemId, title, rawText)
            val kv = v.spaceKeyVersion(spaceId)

            call(
                "POST",
                "/items",
                JSONObject()
                    .put("id", itemId)
                    .put("space_id", spaceId)
                    .put("blob_enc", blob)
                    .put("key_version", kv.toInt()),
            )
            syncAll()
        }

    suspend fun createSpace(name: String): String = withContext(Dispatchers.IO) {
        val v = vault ?: throw RuntimeException("未解锁")
        val spaceId = java.util.UUID.randomUUID().toString()
        val mat = JSONObject(uniffi.pm_mobile.prepareSpace(v, spaceId, name))

        call(
            "POST",
            "/spaces",
            JSONObject()
                .put("id", mat.getString("id"))
                .put("name_enc", mat.getString("name_enc"))
                .put("key_version", mat.getInt("key_version"))
                .put("enc_space_key", mat.getString("enc_space_key")),
        )
        syncAll()
        v.sessionInfo()
    }

    fun parsePreview(raw: String, title: String): String =
        uniffi.pm_mobile.parsePreview(raw, title)

    fun lock() {
        vault?.close()
        vault = null
        token = ""
    }
}
