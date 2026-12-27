import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { OverlayApp } from "./components/OverlayApp";
import { installNativeGuards } from "./lib/nativeGuard";
import "./index.css";

installNativeGuards();

const params = new URLSearchParams(window.location.search);
const isOverlay = params.get("window") === "overlay";

createRoot(document.getElementById("root")!).render(
  <StrictMode>{isOverlay ? <OverlayApp /> : <App />}</StrictMode>
);
