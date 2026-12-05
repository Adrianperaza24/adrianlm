import ReactDOM from "react-dom/client";
import App from "./App";
import "@fontsource/inter/400.css";
import "@fontsource/inter/500.css";
import "@fontsource/inter/600.css";
import "@fontsource/inter/700.css";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "katex/dist/katex.min.css";
import "./index.css";
import "@excalidraw/excalidraw/index.css";

// StrictMode is intentionally omitted: third-party DOM libraries (Plyr, Excalidraw)
// that imperatively mutate the DOM are incompatible with StrictMode's double-invoke
// of effects in development. Without it, effects run once per mount as expected.
ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <App />
);
