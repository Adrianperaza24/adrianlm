import ReactDOM from "react-dom/client";
import App from "./App";
import "./index.css";
import "@excalidraw/excalidraw/index.css";

// StrictMode is intentionally omitted: third-party DOM libraries (Plyr, Excalidraw)
// that imperatively mutate the DOM are incompatible with StrictMode's double-invoke
// of effects in development. Without it, effects run once per mount as expected.
ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <App />
);
