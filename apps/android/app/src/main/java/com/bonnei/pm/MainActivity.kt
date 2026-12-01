package com.bonnei.pm

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            MaterialTheme { PmApp() }
        }
    }
}

// ---------------------------------------------------------------------------
// 数据模型（从 Rust 返回的 JSON 解析）
// ---------------------------------------------------------------------------

data class SpaceUi(val id: String, val name: String, val locked: Boolean)

data class SessionUi(
    val displayName: String,
    val email: String,
    val spaces: List<SpaceUi>,
    val itemCount: Int,
)

data class FieldUi(val label: String, val masked: String, val kind: String) {
    var plain: String? by mutableStateOf(null)
}

data class SectionUi(val title: String?, val fields: List<FieldUi>)

data class ItemUi(
    val id: String,
    val spaceId: String,
    val spaceName: String,
    val title: String,
    val preview: String,
)

data class DetailUi(
    val id: String,
    val title: String,
    val spaceName: String,
    val rawText: String,
    val sections: List<SectionUi>,
)

fun parseSession(json: String): SessionUi {
    val o = JSONObject(json)
    val arr = o.optJSONArray("spaces") ?: JSONArray()
    val spaces = (0 until arr.length()).map {
        val s = arr.getJSONObject(it)
        SpaceUi(s.getString("id"), s.optString("name"), s.optBoolean("locked"))
    }
    return SessionUi(
        displayName = o.optString("display_name", "已解锁"),
        email = o.optString("email", ""),
        spaces = spaces,
        itemCount = o.optInt("item_count", 0),
    )
}

fun parseItems(json: String): List<ItemUi> {
    val arr = JSONArray(json)
    return (0 until arr.length()).map {
        val o = arr.getJSONObject(it)
        ItemUi(
            id = o.getString("id"),
            spaceId = o.getString("space_id"),
            spaceName = o.optString("space_name"),
            title = o.optString("title"),
            preview = o.optString("preview"),
        )
    }
}

fun parseDetail(json: String): DetailUi? {
    if (json.isBlank()) return null
    val o = JSONObject(json)
    val secs = o.optJSONArray("sections") ?: JSONArray()
    val sections = (0 until secs.length()).map { si ->
        val s = secs.getJSONObject(si)
        val fs = s.optJSONArray("fields") ?: JSONArray()
        SectionUi(
            title = if (s.isNull("title")) null else s.optString("title"),
            fields = (0 until fs.length()).map { fi ->
                val f = fs.getJSONObject(fi)
                FieldUi(f.getString("label"), f.optString("masked"), f.optString("kind"))
            },
        )
    }
    return DetailUi(
        id = o.getString("id"),
        title = o.optString("title"),
        spaceName = o.optString("space_name"),
        rawText = o.optString("raw_text"),
        sections = sections,
    )
}

// ---------------------------------------------------------------------------
// 根组件
// ---------------------------------------------------------------------------

@Composable
fun PmApp() {
    var session by remember { mutableStateOf<SessionUi?>(null) }

    if (session == null) {
        UnlockScreen(onUnlocked = { session = parseSession(it) })
    } else {
        MainScreen(
            session = session!!,
            onSessionChanged = { session = parseSession(it) },
            onLock = {
                PmApi.lock()
                session = null
            },
        )
    }
}

@Composable
fun UnlockScreen(onUnlocked: (String) -> Unit) {
    var email by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var server by remember { mutableStateOf(PmApi.base) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    val scope = rememberCoroutineScope()

    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(24.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        Text("账号记事本", fontSize = 26.sp, fontWeight = FontWeight.Bold)
        Spacer(Modifier.height(4.dp))
        Text("密钥只在这台手机上，退出即锁。", color = Color.Gray, fontSize = 13.sp)
        Spacer(Modifier.height(24.dp))

        OutlinedTextField(
            value = email,
            onValueChange = { email = it },
            label = { Text("邮箱") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(12.dp))

        OutlinedTextField(
            value = password,
            onValueChange = { password = it },
            label = { Text("主密码") },
            singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(12.dp))

        OutlinedTextField(
            value = server,
            onValueChange = { server = it; PmApi.base = it },
            label = { Text("服务器") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )

        Spacer(Modifier.height(20.dp))

        Button(
            onClick = {
                if (busy) return@Button
                busy = true
                error = ""
                scope.launch {
                    try {
                        PmApi.base = server
                        val info = PmApi.login(email, password)
                        password = ""
                        onUnlocked(info.toString())
                    } catch (e: Exception) {
                        error = e.message ?: "解锁失败"
                    } finally {
                        busy = false
                    }
                }
            },
            enabled = !busy && email.isNotBlank() && password.isNotBlank(),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (busy) "正在解锁…（密钥派生 1~3 秒）" else "解锁")
        }

        if (error.isNotEmpty()) {
            Spacer(Modifier.height(12.dp))
            Text(error, color = MaterialTheme.colorScheme.error, fontSize = 13.sp)
        }

        Spacer(Modifier.height(16.dp))
        Text(
            "首次使用请先在电脑端（桌面版）创建管理员账号。\n安卓端只做「看」与「记」，不做成员管理和密钥轮换。",
            color = Color.Gray,
            fontSize = 12.sp,
        )
    }
}

// ---------------------------------------------------------------------------
// 主界面
// ---------------------------------------------------------------------------

@Composable
fun MainScreen(
    session: SessionUi,
    onSessionChanged: (String) -> Unit,
    onLock: () -> Unit,
) {
    var query by remember { mutableStateOf("") }
    var activeSpace by remember { mutableStateOf<String?>(null) }
    var items by remember { mutableStateOf<List<ItemUi>>(emptyList()) }
    var detail by remember { mutableStateOf<DetailUi?>(null) }
    var showPaste by remember { mutableStateOf(false) }
    var showNewSpace by remember { mutableStateOf(false) }
    var toast by remember { mutableStateOf("") }

    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current

    LaunchedEffect(query, activeSpace) {
        val j = PmApi.search(query, activeSpace)
        items = parseItems(j)
    }

    Scaffold(
        topBar = {
            Column {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(Color.White)
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = query,
                        onValueChange = { query = it },
                        placeholder = { Text("搜索账号、平台、号码…") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    Spacer(Modifier.width(8.dp))
                    TextButton(onClick = onLock) { Text("锁定") }
                }

                // 空间筛选
                Row(
                    modifier = Modifier
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = 12.dp, vertical = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FilterChip(
                        selected = activeSpace == null,
                        onClick = { activeSpace = null },
                        label = { Text("全部") },
                    )
                    session.spaces.forEach { s ->
                        FilterChip(
                            selected = activeSpace == s.id,
                            onClick = { activeSpace = s.id },
                            label = { Text(if (s.locked) "🔒 ${s.name}" else s.name) },
                        )
                    }
                    AssistChip(
                        onClick = { showNewSpace = true },
                        label = { Text("+ 空间") },
                    )
                }
            }
        },
        floatingActionButton = {
            FloatingActionButton(onClick = { showPaste = true }) { Text("+") }
        },
    ) { padding ->
        if (items.isEmpty()) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(padding),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    if (query.isBlank()) "还没有卡片。点右下角 + 粘贴一段账号资料。" else "没找到「$query」",
                    color = Color.Gray,
                    modifier = Modifier.padding(24.dp),
                )
            }
        } else {
            LazyColumn(modifier = Modifier.padding(padding)) {
                items(items, key = { it.id }) { it ->
                    ListItem(
                        headlineContent = { Text(it.title) },
                        supportingContent = {
                            Text(it.preview, fontFamily = FontFamily.Monospace, fontSize = 12.sp)
                        },
                        trailingContent = { Text(it.spaceName, fontSize = 11.sp, color = Color.Gray) },
                        modifier = Modifier.clickable {
                            scope.launch {
                                val j = withContext(Dispatchers.IO) { PmApi.detail(it.id) }
                                detail = parseDetail(j)
                            }
                        },
                    )
                    HorizontalDivider()
                }
            }
        }
    }

    detail?.let { d ->
        DetailDialog(
            detail = d,
            onClose = { detail = null },
            onCopy = { txt ->
                clipboard.setText(AnnotatedString(txt))
                toast = "已复制"
            },
            onReveal = { si, fi ->
                scope.launch {
                    try {
                        val plain = PmApi.reveal(d.id, si, fi)
                        d.sections[si].fields[fi].plain = plain
                        detail = d.copy()
                    } catch (e: Exception) {
                        toast = e.message ?: "取明文失败"
                    }
                }
            },
        )
    }

    if (showPaste) {
        PasteDialog(
            spaces = session.spaces,
            defaultSpace = activeSpace ?: session.spaces.firstOrNull()?.id ?: "",
            onClose = { showPaste = false },
            onSaved = {
                showPaste = false
                scope.launch {
                    items = parseItems(PmApi.search(query, activeSpace))
                    toast = "已保存"
                }
            },
        )
    }

    if (showNewSpace) {
        NewSpaceDialog(
            onClose = { showNewSpace = false },
            onCreated = { info ->
                showNewSpace = false
                onSessionChanged(info)
            },
        )
    }

    if (toast.isNotEmpty()) {
        LaunchedEffect(toast) {
            kotlinx.coroutines.delay(1500)
            toast = ""
        }
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(bottom = 80.dp),
            contentAlignment = Alignment.BottomCenter,
        ) {
            Surface(color = Color(0xFF1C1C1E), shape = MaterialTheme.shapes.small) {
                Text(toast, color = Color.White, modifier = Modifier.padding(12.dp, 8.dp))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 详情
// ---------------------------------------------------------------------------

@Composable
fun DetailDialog(
    detail: DetailUi,
    onClose: () -> Unit,
    onCopy: (String) -> Unit,
    onReveal: (Int, Int) -> Unit,
) {
    var showRaw by remember { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = onClose,
        confirmButton = { TextButton(onClick = onClose) { Text("关闭") } },
        title = { Text(detail.title) },
        text = {
            Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                Text("空间：${detail.spaceName}", fontSize = 12.sp, color = Color.Gray)
                Spacer(Modifier.height(8.dp))

                detail.sections.forEachIndexed { si, sec ->
                    Text(
                        sec.title ?: "未分组",
                        fontSize = 12.sp,
                        color = Color.Gray,
                        modifier = Modifier.padding(top = 10.dp, bottom = 4.dp),
                    )
                    sec.fields.forEachIndexed { fi, f ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 3.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(f.label, fontSize = 13.sp, modifier = Modifier.width(110.dp))
                            Text(
                                f.plain ?: f.masked,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 13.sp,
                                modifier = Modifier.weight(1f),
                            )
                            if (f.plain == null && f.masked.contains("*")) {
                                TextButton(onClick = { onReveal(si, fi) }) { Text("看") }
                            }
                            TextButton(onClick = { onCopy(f.plain ?: f.masked) }) { Text("复制") }
                        }
                    }
                }

                Spacer(Modifier.height(12.dp))
                TextButton(onClick = { showRaw = !showRaw }) {
                    Text(if (showRaw) "隐藏原文" else "显示原文")
                }
                if (showRaw) {
                    Text(
                        detail.rawText,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        color = Color.DarkGray,
                    )
                } else {
                    Text("原文含明文，默认不展开。", fontSize = 12.sp, color = Color.Gray)
                }
            }
        },
    )
}

// ---------------------------------------------------------------------------
// 粘贴新建
// ---------------------------------------------------------------------------

@Composable
fun PasteDialog(
    spaces: List<SpaceUi>,
    defaultSpace: String,
    onClose: () -> Unit,
    onSaved: () -> Unit,
) {
    var raw by remember { mutableStateOf("") }
    var title by remember { mutableStateOf("") }
    var spaceId by remember { mutableStateOf(defaultSpace) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    var preview by remember { mutableStateOf("") }
    val scope = rememberCoroutineScope()

    LaunchedEffect(raw, title) {
        preview = if (raw.isBlank()) "" else PmApi.parsePreview(raw, title)
    }

    AlertDialog(
        onDismissRequest = onClose,
        confirmButton = {
            TextButton(
                enabled = !busy && raw.isNotBlank() && spaceId.isNotEmpty(),
                onClick = {
                    busy = true
                    error = ""
                    scope.launch {
                        try {
                            PmApi.createItem(spaceId, title, raw)
                            onSaved()
                        } catch (e: Exception) {
                            error = e.message ?: "保存失败"
                        } finally {
                            busy = false
                        }
                    }
                },
            ) { Text(if (busy) "保存中…" else "保存") }
        },
        dismissButton = { TextButton(onClick = onClose) { Text("取消") } },
        title = { Text("粘贴新建") },
        text = {
            Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                OutlinedTextField(
                    value = title,
                    onValueChange = { title = it },
                    label = { Text("标题（留空取第一行）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))

                Text("空间", fontSize = 12.sp, color = Color.Gray)
                Row(
                    modifier = Modifier
                        .horizontalScroll(rememberScrollState())
                        .padding(vertical = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    spaces.forEach { s ->
                        FilterChip(
                            selected = spaceId == s.id,
                            onClick = { spaceId = s.id },
                            label = { Text(s.name) },
                        )
                    }
                }

                OutlinedTextField(
                    value = raw,
                    onValueChange = { raw = it },
                    label = { Text("账号资料原文") },
                    minLines = 6,
                    modifier = Modifier.fillMaxWidth(),
                )

                if (preview.isNotEmpty()) {
                    Spacer(Modifier.height(8.dp))
                    Text("识别结果（只用于打码与搜索）", fontSize = 12.sp, color = Color.Gray)
                    Text(preview, fontSize = 11.sp, fontFamily = FontFamily.Monospace)
                }

                if (error.isNotEmpty()) {
                    Spacer(Modifier.height(8.dp))
                    Text(error, color = MaterialTheme.colorScheme.error, fontSize = 12.sp)
                }
            }
        },
    )
}

@Composable
fun NewSpaceDialog(onClose: () -> Unit, onCreated: (String) -> Unit) {
    var name by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    val scope = rememberCoroutineScope()

    AlertDialog(
        onDismissRequest = onClose,
        confirmButton = {
            TextButton(
                enabled = !busy && name.isNotBlank(),
                onClick = {
                    busy = true
                    error = ""
                    scope.launch {
                        try {
                            onCreated(PmApi.createSpace(name.trim()))
                        } catch (e: Exception) {
                            error = e.message ?: "创建失败"
                        } finally {
                            busy = false
                        }
                    }
                },
            ) { Text(if (busy) "创建中…" else "创建") }
        },
        dismissButton = { TextButton(onClick = onClose) { Text("取消") } },
        title = { Text("新建空间") },
        text = {
            Column {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("空间名称") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (error.isNotEmpty()) {
                    Spacer(Modifier.height(8.dp))
                    Text(error, color = MaterialTheme.colorScheme.error, fontSize = 12.sp)
                }
            }
        },
    )
}
