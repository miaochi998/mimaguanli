import ReactDOM from "react-dom/client";
import App from "./App";

// 不用 StrictMode：它会让 effect 双调用，导致每次搜索发两遍请求。
ReactDOM.createRoot(document.getElementById("root")!).render(<App />);
