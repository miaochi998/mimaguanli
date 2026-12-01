import ReactDOM from "react-dom/client";
import App from "./App";
import { initWasm } from "./api";

// 先加载 WASM 再渲染：解锁页需要它来派生密钥
initWasm()
  .then(() => {
    ReactDOM.createRoot(document.getElementById("root")!).render(<App />);
  })
  .catch((e) => {
    document.getElementById("root")!.textContent =
      "WASM 加载失败，请刷新页面重试。详情：" + String(e);
  });
