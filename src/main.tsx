import ReactDOM from "react-dom/client";
import App from "./App";
import { ScanViewfinder } from "./components/Auth/ScanViewfinder";
import "@xterm/xterm/css/xterm.css";
import "./styles.css";
import { initializeSpecs } from "./specs";
import { specRegistry } from "./services/figy-spec-registry";
import { seedFromHistory } from "./services/recent-dirs";

const root = ReactDOM.createRoot(document.getElementById("root") as HTMLElement);

/*
  The QR viewfinder is its own window on the same bundle, told apart by the
  query it was opened with. It is a frame and two buttons; starting the
  terminal, the spec registry and the recent-directory list behind it would be
  starting the whole app a second time to draw a rectangle.
*/
if (new URLSearchParams(window.location.search).get("view") === "auth-scan") {
  document.documentElement.classList.add("scan-window");
  root.render(<ScanViewfinder />);
} else {
  initializeSpecs();
  specRegistry.loadUserSpecs();
  seedFromHistory();
  root.render(<App />);
}
