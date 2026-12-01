import { useEffect, useState } from "react";
import { api, checkStatus, errText, SessionInfo } from "./api";
import { Workspace } from "./Workspace";
import "./styles.css";

export default function App() {
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [initialized, setInitialized] = useState<boolean | null>(null);

  useEffect(() => {
    checkStatus(window.location.origin)
      .then(setInitialized)
      .catch(() => setInitialized(true)); // 查不到就当已初始化，走登录
  }, []);

  if (!session) {
    if (initialized === null) {
      return <div className="empty">正在连接服务器…</div>;
    }
    return initialized ? (
      <Unlock onDone={setSession} />
    ) : (
      <Setup onDone={setSession} />
    );
  }

  return (
    <Workspace
      session={session}
      onLogout={() => {
        api.logout();
        setSession(null);
      }}
    />
  );
}

// ---------------------------------------------------------------------------
// 首次初始化：创建管理员
// ---------------------------------------------------------------------------

function Setup({ onDone }: { onDone: (s: SessionInfo) => void }) {
  const server = window.location.origin;
  const [employeeNo, setEmployeeNo] = useState("");
  const [email, setEmail] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [password2, setPassword2] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [recoveryCode, setRecoveryCode] = useState("");

  const passwordOk = password.length >= 12;
  const match = password === password2;

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (busy) return;
    if (!passwordOk) {
      setErr("主密码至少 12 位（或 4 个词）");
      return;
    }
    if (!match) {
      setErr("两次输入的主密码不一致");
      return;
    }
    setErr("");
    setBusy(true);
    try {
      const code = await api.register(server, employeeNo, email, displayName, password);
      setRecoveryCode(code);
    } catch (e2) {
      setErr(errText(e2));
    } finally {
      setBusy(false);
    }
  }

  async function finish() {
    setBusy(true);
    try {
      const s = await api.login(server, email.trim(), password);
      setPassword("");
      onDone(s);
    } catch (e2) {
      setErr(errText(e2));
      setBusy(false);
    }
  }

  // 恢复码必须抄下来之后再放行
  if (recoveryCode) {
    return (
      <div className="unlock-wrap">
        <div className="unlock-card" style={{ width: 460 }}>
          <h1>这是你的恢复码</h1>
          <p className="sub">
            把它抄在纸上，放进抽屉或保险柜。<b>主密码忘了，这是唯一的生路。</b>
            <br />
            它只显示这一次，之后再也查不到。
          </p>

          <div
            className="raw"
            style={{
              fontFamily: "var(--mono)",
              fontSize: 15,
              letterSpacing: "0.12em",
              textAlign: "center",
              padding: 18,
              userSelect: "text",
            }}
          >
            {recoveryCode.match(/.{1,5}/g)?.join(" ")}
          </div>

          <p className="hint">
            建议：抄两遍，一份放家里一份放公司；不要拍照存手机，不要发微信。
          </p>

          <button
            className="btn-primary"
            style={{ marginTop: 16 }}
            disabled={busy}
            onClick={finish}
          >
            {busy ? "正在解锁…" : "我已抄下，进入"}
          </button>
          <div className="err">{err}</div>
        </div>
      </div>
    );
  }

  return (
    <div className="unlock-wrap">
      <form className="unlock-card" onSubmit={submit} style={{ width: 420 }}>
        <h1>首次使用</h1>
        <p className="sub">
          这个服务器还没有账号。创建第一个管理员（就是你自己）。
        </p>

        <div className="field">
          <label>工号</label>
          <input value={employeeNo} onChange={(e) => setEmployeeNo(e.target.value)} placeholder="001" />
        </div>

        <div className="field">
          <label>姓名</label>
          <input value={displayName} onChange={(e) => setDisplayName(e.target.value)} placeholder="张三" />
        </div>

        <div className="field">
          <label>邮箱（以后用它登录）</label>
          <input value={email} onChange={(e) => setEmail(e.target.value)} placeholder="zhang@bonnei.com" />
        </div>

        <div className="field">
          <label>主密码（至少 12 位）</label>
          <input
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            autoComplete="new-password"
          />
        </div>

        <div className="field">
          <label>再输一遍</label>
          <input
            type="password"
            value={password2}
            onChange={(e) => setPassword2(e.target.value)}
            autoComplete="new-password"
          />
        </div>

        <button
          className="btn-primary"
          type="submit"
          disabled={busy || !employeeNo || !email || !displayName || !passwordOk || !match}
        >
          {busy ? "正在生成密钥…（约 1~2 秒）" : "创建管理员"}
        </button>

        <p className="hint" style={{ marginTop: 12 }}>
          主密码不会上传，服务器只存用它派生出来的验证值。所以<b>忘了就找不回</b>。
        </p>

        <div className="err">{err}</div>
      </form>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 登录
// ---------------------------------------------------------------------------

function Unlock({ onDone }: { onDone: (s: SessionInfo) => void }) {
  const [server] = useState(window.location.origin);
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (busy) return;
    setErr("");
    setBusy(true);
    try {
      const s = await api.login(server, email.trim(), password);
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
        <p className="sub">密钥只在浏览器内存里，刷新页面即锁。</p>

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

        <button className="btn-primary" type="submit" disabled={busy || !email || !password}>
          {busy ? "正在解锁…（密钥派生约 1~2 秒）" : "解锁"}
        </button>

        <p className="hint" style={{ marginTop: 14 }}>
          浏览器无法安全保存密钥，所以每次打开都要重新输入主密码。
        </p>

        <div className="err">{err}</div>
      </form>
    </div>
  );
}
