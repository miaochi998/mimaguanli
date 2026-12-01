import { useEffect, useState } from "react";
import { api, errText, SessionInfo } from "./api";
import { Workspace } from "./Workspace";

const DEFAULT_SERVER = "https://app.bonnei.com";

export default function App() {
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    api
      .session()
      .then((s) => setSession(s))
      .catch(() => setSession(null))
      .finally(() => setLoading(false));
  }, []);

  if (loading) {
    return <div className="empty">正在恢复会话…</div>;
  }

  if (!session) {
    return (
      <Unlock
        onDone={(s) => setSession(s)}
      />
    );
  }

  return (
    <Workspace
      session={session}
      onLogout={async () => {
        await api.logout().catch(() => {});
        setSession(null);
      }}
    />
  );
}

function Unlock({ onDone }: { onDone: (s: SessionInfo) => void }) {
  const [server, setServer] = useState(DEFAULT_SERVER);
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [advanced, setAdvanced] = useState(false);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (busy) return;
    setErr("");
    setBusy(true);
    try {
      const s = await api.login(server.trim(), email.trim(), password);
      setPassword("");
      onDone(s);
    } catch (e2) {
      setErr(errText(e2));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="unlock-wrap">
      <form className="unlock-card" onSubmit={submit}>
        <h1>账号记事本</h1>
        <p className="sub">用你的主密码解锁。主密码不会离开这台电脑。</p>

        <div className="field">
          <label>邮箱</label>
          <input
            autoFocus
            value={email}
            onChange={(e) => setEmail(e.target.value)}
            placeholder="zhang@bonnei.com"
            autoComplete="username"
          />
        </div>

        <div className="field">
          <label>主密码</label>
          <input
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder="12 位以上，或 4 个词"
            autoComplete="current-password"
          />
        </div>

        {advanced && (
          <div className="field">
            <label>服务器地址</label>
            <input value={server} onChange={(e) => setServer(e.target.value)} />
          </div>
        )}

        <button className="btn-primary" type="submit" disabled={busy || !email || !password}>
          {busy ? "正在解锁…（Argon2id 计算中）" : "解锁"}
        </button>

        <p className="hint">
          <button
            type="button"
            className="btn"
            style={{ padding: "2px 8px", fontSize: 12 }}
            onClick={() => setAdvanced((v) => !v)}
          >
            {advanced ? "收起" : "服务器设置"}
          </button>
        </p>

        <div className="err">{err}</div>
      </form>
    </div>
  );
}
