/**
 * Web 端 API 层。
 *
 * 关键差异（与桌面端）：
 * - 加解密在 WASM 里做，密钥只存在于 WASM 线性内存
 * - 网络请求用浏览器 fetch
 * - **不做「记住此设备」**，刷新即锁（docs/08 W5）
 * - 高危操作由服务端按 device_type=web 拒绝，这里也不提供入口
 */
import init, {
  make_register_material,
  parse_preview,
  pre_derive,
  unlock_with_preauth,
  type PreAuth,
  type WebVault,
} from "./wasm/pm_wasm.js";

export interface KdfParams {
  m: number;
  t: number;
  p: number;
}

export interface SpaceView {
  id: string;
  name: string;
  role: string;
  locked: boolean;
}

export interface FieldView {
  label: string;
  masked: string;
  kind: string;
  plain?: string;
}

export interface SectionView {
  title: string | null;
  fields: FieldView[];
}

export interface ItemView {
  id: string;
  space_id: string;
  space_name: string;
  title: string;
  preview: string;
  tags: string[];
}

export interface ItemDetailView {
  id: string;
  title: string;
  space_name: string;
  raw_text: string;
  sections: SectionView[];
}

export interface SessionInfo {
  email: string;
  display_name: string;
  spaces: SpaceView[];
  item_count: number;
}

interface PreloginResp {
  kdf_salt: string;
  kdf_params: KdfParams;
  totp_required: boolean;
}

interface LoginResp {
  token: string;
  user: {
    id: string;
    email: string;
    display_name: string;
    enc_private_key: string;
  };
  spaces: Array<{
    id: string;
    name_enc: string;
    role: string;
    key_version: number;
    enc_space_key: string;
    locked: boolean;
  }>;
}

let vault: WebVault | null = null;
let serverBase = "";
let token = "";
let wasmReady = false;

/** 初始化 WASM（页面启动时调用一次）。 */
export async function initWasm(): Promise<void> {
  if (wasmReady) return;
  await init();
  wasmReady = true;
}

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const resp = await fetch(`${serverBase}/api/v1${path}`, {
    ...init,
    headers: {
      "content-type": "application/json",
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...(init?.headers ?? {}),
    },
  });

  if (!resp.ok) {
    const text = await resp.text();
    let msg = text;
    try {
      const j = JSON.parse(text);
      msg = j?.error?.message ?? text;
    } catch {
      /* 非 JSON 错误体，原样用 */
    }
    throw new Error(`${msg}（HTTP ${resp.status}）`);
  }

  if (resp.status === 204) return undefined as T;
  return (await resp.json()) as T;
}

async function syncAll(): Promise<void> {
  if (!vault) return;
  for (let i = 0; i < 200; i++) {
    const since = Math.floor(vault.last_seq());
    const batch = await call<{ has_more: boolean }>(
      `/sync/changes?since=${since}&limit=200`,
    );
    vault.apply_sync(JSON.stringify(batch));
    if (!batch.has_more) break;
  }
}

interface RegisterMaterial {
  id: string;
  salt: string;
  kdf_params: KdfParams;
  auth_key: string;
  public_key: string;
  enc_private_key: string;
  enc_master_for_recovery: string;
  recovery_proof: string;
  recovery_code: string;
}

/** 查询服务器是否已初始化（未初始化才显示「创建管理员」）。 */
export async function checkStatus(server: string): Promise<boolean> {
  const base = server.replace(/\/+$/, "");
  const resp = await fetch(`${base}/api/v1/auth/status`);
  if (!resp.ok) throw new Error(`服务器返回 ${resp.status}`);
  const j = (await resp.json()) as { initialized: boolean };
  return j.initialized;
}

export const api = {
  /** 创建首个管理员，返回恢复码（必须让用户抄下）。 */
  async register(
    server: string,
    employeeNo: string,
    email: string,
    displayName: string,
    password: string,
  ): Promise<string> {
    serverBase = server.replace(/\/+$/, "");
    token = "";

    const mat = JSON.parse(make_register_material(password)) as RegisterMaterial;

    await call("/auth/register", {
      method: "POST",
      body: JSON.stringify({
        id: mat.id,
        employee_no: employeeNo,
        email,
        display_name: displayName,
        kdf_salt: mat.salt,
        kdf_params: mat.kdf_params,
        auth_key: mat.auth_key,
        public_key: mat.public_key,
        enc_private_key: mat.enc_private_key,
        enc_master_for_recovery: mat.enc_master_for_recovery,
        recovery_proof: mat.recovery_proof,
      }),
    });

    return mat.recovery_code;
  },

  /** 解锁。一次 Argon2id，登录与解锁共用。 */
  async login(server: string, email: string, password: string): Promise<SessionInfo> {
    serverBase = server.replace(/\/+$/, "");
    token = "";

    const pre = await call<PreloginResp>("/auth/prelogin", {
      method: "POST",
      body: JSON.stringify({ email }),
    });

    const preAuth: PreAuth = pre_derive(
      password,
      pre.kdf_salt,
      pre.kdf_params.m,
      pre.kdf_params.t,
      pre.kdf_params.p,
    );

    const resp = await call<LoginResp>("/auth/login", {
      method: "POST",
      body: JSON.stringify({
        email,
        auth_key: preAuth.auth_key,
        device: {
          name: "浏览器",
          os: navigator.platform || "web",
          device_type: "web",
        },
      }),
    });

    token = resp.token;

    const bundle = JSON.stringify({
      user_id: resp.user.id,
      kdf_salt: pre.kdf_salt,
      kdf_params: pre.kdf_params,
      enc_private_key: resp.user.enc_private_key,
      spaces: resp.spaces,
    });

    vault = unlock_with_preauth(preAuth, bundle);
    vault.set_identity(email, resp.user.display_name);

    await syncAll();

    return JSON.parse(vault.session_info()) as SessionInfo;
  },

  /** 锁定：丢弃 WASM 里的会话（密钥随对象析构）。 */
  logout(): void {
    vault = null;
    token = "";
  },

  hasSession(): boolean {
    return vault !== null;
  },

  // 与桌面端保持相同的 Promise 接口，组件才能完全复用
  async search(query: string, spaceId?: string): Promise<ItemView[]> {
    if (!vault) return [];
    return JSON.parse(vault.search(query, spaceId ?? "")) as ItemView[];
  },

  async detail(id: string): Promise<ItemDetailView | null> {
    if (!vault) return null;
    const s = vault.detail(id);
    return s ? (JSON.parse(s) as ItemDetailView) : null;
  },

  async reveal(itemId: string, sectionIdx: number, fieldIdx: number): Promise<string> {
    if (!vault) throw new Error("未解锁");
    const plain = vault.reveal(itemId, sectionIdx, fieldIdx);

    // 审计上报：失败不阻塞用户看密码
    call("/audit/report", {
      method: "POST",
      body: JSON.stringify({ action: "view.secret", item_id: itemId }),
    }).catch(() => {
      /* 忽略 */
    });

    return plain;
  },

  /** 新建空间。客户端生成 space_key 并用自己公钥封装，服务端只见密文。 */
  async createSpace(name: string): Promise<SpaceView> {
    if (!vault) throw new Error("未解锁");

    const spaceId = crypto.randomUUID();
    const mat = JSON.parse(vault.prepare_space(spaceId, name)) as {
      id: string;
      name_enc: string;
      key_version: number;
      enc_space_key: string;
    };

    await call("/spaces", {
      method: "POST",
      body: JSON.stringify({
        id: mat.id,
        name_enc: mat.name_enc,
        key_version: mat.key_version,
        enc_space_key: mat.enc_space_key,
      }),
    });

    // 空间变更需要重新拉同步，才能拿到解密后的空间名
    await syncAll();

    const info = JSON.parse(vault.session_info()) as SessionInfo;
    const found = info.spaces.find((s) => s.id === spaceId);
    if (!found) throw new Error("空间创建后未能重新加载，请刷新页面");
    return found;
  },

  async createItem(spaceId: string, title: string, rawText: string): Promise<ItemView> {
    if (!vault) throw new Error("未解锁");

    const itemId = crypto.randomUUID();
    const blob = vault.encrypt_item(spaceId, itemId, title, rawText);
    const keyVersion = vault.space_key_version(spaceId);

    await call("/items", {
      method: "POST",
      body: JSON.stringify({
        id: itemId,
        space_id: spaceId,
        blob_enc: blob,
        key_version: keyVersion,
      }),
    });

    await syncAll();

    const found = (await api.search("", spaceId)).find((i) => i.id === itemId);
    return (
      found ?? {
        id: itemId,
        space_id: spaceId,
        space_name: "",
        title,
        preview: "",
        tags: [],
      }
    );
  },

  async sync(): Promise<number> {
    await syncAll();
    return vault ? Math.floor(vault.last_seq()) : 0;
  },

  async parsePreview(raw: string, title: string): Promise<SectionView[]> {
    return JSON.parse(parse_preview(raw, title)) as SectionView[];
  },
};

export function errText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}
