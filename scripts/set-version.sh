#!/usr/bin/env bash
# 把 tag 里的版本号注入到各处的清单文件。
#
# 用法：scripts/set-version.sh 0.2.0
#
# 只在 CI 的工作副本里执行，不提交回仓库——tag 是唯一真源。

set -euo pipefail

VERSION="${1:?用法: set-version.sh <版本号，如 0.2.0>}"

# 校验：只允许 数字.数字.数字（可带 -pre 后缀）
if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "版本号格式不合法：$VERSION" >&2
  exit 1
fi

echo "注入版本号：$VERSION"

# 1) workspace 版本（所有 Rust crate 继承它）
python3 - "$VERSION" <<'PY'
import re, sys, pathlib
v = sys.argv[1]
p = pathlib.Path("Cargo.toml")
s = p.read_text()
s = re.sub(r'(?m)^version = ".*"$', f'version = "{v}"', s, count=1)
p.write_text(s)
PY

# 2) 桌面端 package.json
python3 - "$VERSION" <<'PY'
import json, sys, pathlib
v = sys.argv[1]
for path in ["apps/desktop/package.json", "apps/web/package.json"]:
    p = pathlib.Path(path)
    d = json.loads(p.read_text())
    d["version"] = v
    p.write_text(json.dumps(d, indent=2, ensure_ascii=False) + "\n")
PY

# 3) Tauri 配置
python3 - "$VERSION" <<'PY'
import json, sys, pathlib
v = sys.argv[1]
p = pathlib.Path("apps/desktop/src-tauri/tauri.conf.json")
d = json.loads(p.read_text())
d["version"] = v
p.write_text(json.dumps(d, indent=2, ensure_ascii=False) + "\n")
PY

# 4) Android
python3 - "$VERSION" <<'PY'
import re, sys, pathlib
v = sys.argv[1]
# versionCode 用「主.次.补丁」拼成整数，保证单调递增
parts = re.findall(r"\d+", v.split("-")[0])
while len(parts) < 3:
    parts.append("0")
code = int(parts[0]) * 10000 + int(parts[1]) * 100 + int(parts[2])

p = pathlib.Path("apps/android/app/build.gradle.kts")
s = p.read_text()
s = re.sub(r"versionCode = \d+", f"versionCode = {code}", s)
s = re.sub(r'versionName = "[^"]*"', f'versionName = "{v}"', s)
p.write_text(s)
PY

echo "完成"
