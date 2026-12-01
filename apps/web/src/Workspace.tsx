import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  api,
  errText,
  FieldView,
  ItemDetailView,
  ItemView,
  SectionView,
  SessionInfo,
  SpaceView,
} from "./api";

const KIND_LABEL: Record<string, string> = {
  password: "密码",
  phone: "手机",
  email: "邮箱",
  account: "账号",
  sensitive: "敏感",
  plain: "文本",
};

export function Workspace({ session, onLogout }: { session: SessionInfo; onLogout: () => void }) {
  const [spaces, setSpaces] = useState<SpaceView[]>(session.spaces);
  const [newSpace, setNewSpace] = useState<string | null>(null);
  const [activeSpace, setActiveSpace] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<ItemView[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<ItemDetailView | null>(null);
  const [pasteOpen, setPasteOpen] = useState(false);
  const [toast, setToast] = useState("");

  const toastTimer = useRef<number | undefined>(undefined);
  const showToast = useCallback((msg: string) => {
    setToast(msg);
    window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(""), 1800);
  }, []);

  useEffect(() => {
    let alive = true;
    const t = window.setTimeout(() => {
      api
        .search(query, activeSpace ?? undefined)
        .then((r) => {
          if (alive) setItems(r);
        })
        .catch(() => {});
    }, 120);
    return () => {
      alive = false;
      window.clearTimeout(t);
    };
  }, [query, activeSpace]);

  const open = useCallback(async (id: string) => {
    setSelected(id);
    try {
      setDetail(await api.detail(id));
    } catch {
      setDetail(null);
    }
  }, []);

  const copy = useCallback(
    async (text: string) => {
      try {
        await navigator.clipboard.writeText(text);
        showToast("已复制");
      } catch {
        showToast("复制失败：系统拒绝了剪贴板写入");
      }
    },
    [showToast],
  );

  const counts = useMemo(() => {
    const m: Record<string, number> = {};
    for (const it of items) m[it.space_id] = (m[it.space_id] ?? 0) + 1;
    return m;
  }, [items]);

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="brand">账号记事本</div>

        <div
          className={`side-item ${activeSpace === null ? "active" : ""}`}
          onClick={() => setActiveSpace(null)}
        >
          <span>全部</span>
          <span className="count">{items.length}</span>
        </div>

        <div
          className="side-section"
          style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}
        >
          <span>空间</span>
          <button className="icon-btn" title="新建空间" onClick={() => setNewSpace("")}>
            +
          </button>
        </div>
        {spaces.map((s) => (
          <div
            key={s.id}
            className={`side-item ${activeSpace === s.id ? "active" : ""}`}
            onClick={() => setActiveSpace(s.id)}
          >
            <span>{s.name || "（未命名）"}</span>
            <span className="count">{s.locked ? "🔒" : counts[s.id] ?? ""}</span>
          </div>
        ))}

        <div className="spacer" />
        <div className="foot">{session.display_name}</div>
        <div className="foot">
          <button className="btn" style={{ padding: "3px 10px", fontSize: 12 }} onClick={onLogout}>
            锁定
          </button>
        </div>
      </aside>

      <div className="main">
        <div className="topbar">
          <input
            autoFocus
            className="search"
            placeholder="搜索账号、平台、号码、备注…（支持拼音首字母）"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setQuery("");
            }}
          />
          <button className="btn" onClick={() => setPasteOpen(true)}>
            + 粘贴新建
          </button>
        </div>

        <div style={{ display: "flex", flex: 1, minHeight: 0 }}>
          <div className="results" style={{ width: detail ? 360 : "100%", flexShrink: 0 }}>
            {items.length === 0 ? (
              <div className="empty">
                {query ? (
                  <>没找到「{query}」</>
                ) : (
                  <>
                    还没有卡片。
                    <br />
                    点右上角「粘贴新建」，把 Excel 里的一段直接粘进来。
                  </>
                )}
              </div>
            ) : (
              items.map((it) => (
                <div
                  key={it.id}
                  className={`row ${selected === it.id ? "active" : ""}`}
                  onClick={() => open(it.id)}
                >
                  <div>
                    <div className="t">{it.title || "（无标题）"}</div>
                    <div className="p">{it.preview}</div>
                  </div>
                  <span className="badge">{it.space_name}</span>
                </div>
              ))
            )}
          </div>

          {detail && (
            <DetailPanel
              detail={detail}
              onCopy={copy}
              onToast={showToast}
              onClose={() => {
                setDetail(null);
                setSelected(null);
              }}
            />
          )}
        </div>
      </div>

      {pasteOpen && (
        <PasteModal
          spaces={spaces}
          defaultSpace={activeSpace ?? spaces[0]?.id ?? ""}
          onClose={() => setPasteOpen(false)}
          onSaved={async (created) => {
            setPasteOpen(false);
            showToast("已保存");
            try {
              setItems(await api.search(query, activeSpace ?? undefined));
            } catch {
              /* 忽略 */
            }
            if (created) open(created.id);
          }}
        />
      )}

      {newSpace !== null && (
        <div className="overlay" onClick={() => setNewSpace(null)}>
          <div className="modal" style={{ width: 420 }} onClick={(e) => e.stopPropagation()}>
            <div className="head">
              <span>新建空间</span>
            </div>
            <div className="body">
              <div className="field">
                <label>空间名称（如：财务、抖音运营）</label>
                <input
                  autoFocus
                  value={newSpace}
                  onChange={(e) => setNewSpace(e.target.value)}
                  placeholder="财务"
                />
              </div>
              <p className="hint">
                空间是权限的最小单位：同一空间的人可以互相看到对方的卡片。
              </p>
            </div>
            <div className="foot">
              <button className="btn" onClick={() => setNewSpace(null)}>
                取消
              </button>
              <button
                className="btn btn-primary"
                style={{ width: "auto" }}
                disabled={!newSpace.trim()}
                onClick={async () => {
                  try {
                    const created = await api.createSpace(newSpace.trim());
                    setSpaces((prev) => [...prev, created]);
                    setActiveSpace(created.id);
                    setNewSpace(null);
                    showToast("空间已创建");
                  } catch (e) {
                    showToast(errText(e));
                  }
                }}
              >
                创建
              </button>
            </div>
          </div>
        </div>
      )}

      {toast && <div className="toast">{toast}</div>}
    </div>
  );
}

// ---------------------------------------------------------------------------
// 详情
// ---------------------------------------------------------------------------

function DetailPanel({
  detail,
  onCopy,
  onToast,
  onClose,
}: {
  detail: ItemDetailView;
  onCopy: (t: string) => void;
  onToast: (m: string) => void;
  onClose: () => void;
}) {
  const [sections, setSections] = useState<SectionView[]>(detail.sections);
  const [showRaw, setShowRaw] = useState(false);

  useEffect(() => {
    setSections(detail.sections);
    setShowRaw(false);
  }, [detail]);

  async function reveal(si: number, fi: number) {
    const current = sections[si].fields[fi];

    if (current.plain !== undefined) {
      const next = sections.map((s) => ({
        ...s,
        fields: s.fields.map((x) => ({ ...x })),
      }));
      next[si].fields[fi] = { ...next[si].fields[fi], plain: undefined };
      setSections(next);
      return;
    }

    try {
      const plain = await api.reveal(detail.id, si, fi);
      const next = sections.map((s) => ({
        ...s,
        fields: s.fields.map((x) => ({ ...x })),
      }));
      next[si].fields[fi] = { ...next[si].fields[fi], plain };
      setSections(next);
    } catch (e) {
      onToast(errText(e));
    }
  }

  return (
    <div className="detail">
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "start" }}>
        <div>
          <h2>{detail.title || "（无标题）"}</h2>
          <div className="meta">空间：{detail.space_name}</div>
        </div>
        <button className="btn" onClick={onClose}>
          关闭
        </button>
      </div>

      {sections.map((sec, si) => (
        <div className="sec" key={si}>
          <div className="sec-title">{sec.title ?? "未分组"}</div>
          {sec.fields.map((f, fi) => (
            <FieldRow key={fi} field={f} onReveal={() => reveal(si, fi)} onCopy={onCopy} />
          ))}
        </div>
      ))}

      {/* 原始文本默认折叠：正文里含明文密码，一打开就全暴露等于打码失效 */}
      <div className="sec">
        <div
          className="sec-title"
          style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}
        >
          <span>原始文本</span>
          <button
            className="btn"
            style={{ padding: "1px 8px", fontSize: 11 }}
            onClick={() => setShowRaw((v) => !v)}
          >
            {showRaw ? "隐藏" : "显示原文"}
          </button>
        </div>
        {showRaw ? (
          <div className="raw">{detail.raw_text}</div>
        ) : (
          <p className="hint" style={{ margin: 0 }}>
            原文包含明文，默认不展开。
          </p>
        )}
      </div>
    </div>
  );
}

function FieldRow({
  field,
  onReveal,
  onCopy,
}: {
  field: FieldView;
  onReveal: () => void;
  onCopy: (t: string) => void;
}) {
  const shown = field.plain ?? field.masked;
  const isMasked = field.plain === undefined && field.masked.includes("*");

  return (
    <div className="kv">
      <div className="k" title={field.label}>
        {field.label}
        <span className="tag" style={{ marginLeft: 6 }}>
          {KIND_LABEL[field.kind] ?? field.kind}
        </span>
      </div>
      <div className={`v ${field.plain === undefined ? "masked" : ""}`}>{shown}</div>
      <div className="acts">
        {isMasked && (
          <button className="icon-btn" title="显示/隐藏" onClick={onReveal}>
            👁
          </button>
        )}
        <button className="icon-btn" title="复制" onClick={() => onCopy(shown)}>
          ⧉
        </button>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 粘贴新建
// ---------------------------------------------------------------------------

function PasteModal({
  spaces,
  defaultSpace,
  onClose,
  onSaved,
}: {
  spaces: SpaceView[];
  defaultSpace: string;
  onClose: () => void;
  onSaved: (created: ItemView | null) => void;
}) {
  const [raw, setRaw] = useState("");
  const [title, setTitle] = useState("");
  const [spaceId, setSpaceId] = useState(defaultSpace);
  const [preview, setPreview] = useState<SectionView[]>([]);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");

  useEffect(() => {
    let alive = true;
    const t = window.setTimeout(() => {
      if (!raw.trim()) {
        setPreview([]);
        return;
      }
      api
        .parsePreview(raw, title)
        .then((p) => {
          if (alive) setPreview(p);
        })
        .catch(() => {});
    }, 200);
    return () => {
      alive = false;
      window.clearTimeout(t);
    };
  }, [raw, title]);

  async function save() {
    if (!spaceId) {
      setErr("还没有可用的空间");
      return;
    }
    setBusy(true);
    setErr("");
    try {
      const item = await api.createItem(spaceId, title, raw);
      onSaved(item);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="overlay" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="head">
          <span>粘贴新建</span>
          <button className="btn" onClick={onClose}>
            取消
          </button>
        </div>

        <div className="body">
          <div className="field">
            <label>标题（留空则自动取正文第一行）</label>
            <input value={title} onChange={(e) => setTitle(e.target.value)} placeholder="自动识别" />
          </div>

          <div className="field">
            <label>空间</label>
            <select
              value={spaceId}
              onChange={(e) => setSpaceId(e.target.value)}
              style={{
                width: "100%",
                padding: "10px 12px",
                borderRadius: 8,
                border: "1px solid var(--line)",
              }}
            >
              {spaces.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </select>
          </div>

          <div className="field">
            <label>把账号资料原样粘进来（识别错了不影响原文）</label>
            <textarea
              className="paste-box"
              value={raw}
              onChange={(e) => setRaw(e.target.value)}
              placeholder={"磐实新材料支付宝\n\n账户名称:xxx\n登录密码：xxx"}
            />
          </div>

          {preview.length > 0 && (
            <div>
              <div className="sec-title">识别结果（只用于打码与搜索，原文一字不改）</div>
              {preview.map((sec, i) => (
                <div className="sec" key={i}>
                  <div className="sec-title">{sec.title ?? "未分组"}</div>
                  {sec.fields.map((f, j) => (
                    <div className="kv" key={j}>
                      <div className="k">{f.label}</div>
                      <div className="v masked">{f.masked}</div>
                      <span className="tag">{KIND_LABEL[f.kind] ?? f.kind}</span>
                    </div>
                  ))}
                </div>
              ))}
            </div>
          )}

          <div className="err">{err}</div>
        </div>

        <div className="foot">
          <button className="btn" onClick={onClose}>
            取消
          </button>
          <button
            className="btn btn-primary"
            style={{ width: "auto" }}
            disabled={busy || !raw.trim()}
            onClick={save}
          >
            {busy ? "加密并保存中…" : "保存"}
          </button>
        </div>
      </div>
    </div>
  );
}
