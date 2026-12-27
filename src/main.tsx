import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { OverlayApp } from "./components/OverlayApp";
import { installNativeGuards } from "./lib/nativeGuard";
import "./index.css";

const params = new URLSearchParams(window.location.search);
const isOverlay = params.get("window") === "overlay";

if (isOverlay) {
  document.documentElement.classList.add("overlay-mode");
  document.documentElement.classList.remove("dark");
  document.body.classList.add("overlay-mode");
  document.documentElement.style.background = "transparent";
  document.body.style.background = "transparent";
} else {
  installNativeGuards();
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>{isOverlay ? <OverlayApp /> : <App />}</StrictMode>
);
