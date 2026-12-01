import { invoke } from "@tauri-apps/api/core";

// ---------------------------------------------------------------------------
// 类型（与 Rust 侧 commands.rs 对应）
// ---------------------------------------------------------------------------

export interface KdfParams {
  m: number;
  t: number;
  p: number;
}

export interface PreloginInfo {
  kdf_salt: string;
  kdf_params: KdfParams;
  totp_required: boolean;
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
  /** 一旦前端调 reveal 拿到明文，就存在这里 */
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

// ---------------------------------------------------------------------------
// 命令封装
// ---------------------------------------------------------------------------

export const api = {
  prelogin: (server: string, email: string) =>
    invoke<PreloginInfo>("app_prelogin", { server, email }),

  login: (server: string, email: string, password: string) =>
    invoke<SessionInfo>("app_login", { server, email, password }),

  logout: () => invoke<void>("app_logout"),

  session: () => invoke<SessionInfo | null>("app_session"),

  search: (query: string, spaceId?: string) =>
    invoke<ItemView[]>("app_search", { query, spaceId: spaceId ?? null }),

  detail: (id: string) => invoke<ItemDetailView | null>("app_item_detail", { id }),

  reveal: (itemId: string, sectionIdx: number, fieldIdx: number) =>
    invoke<string>("app_reveal", { itemId, sectionIdx, fieldIdx }),

  createItem: (spaceId: string, title: string, rawText: string) =>
    invoke<ItemView>("app_create_item", { spaceId, title, rawText }),

  createSpace: (name: string) => invoke<SpaceView>("app_create_space", { name }),

  sync: () => invoke<number>("app_sync"),

  parsePreview: (raw: string, title: string) =>
    invoke<SectionView[]>("app_parse_preview", { raw, title }),
};

/** 简易错误提示提取：Rust 的 Err(String) 会原样传过来 */
export function errText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}
