/**
 * Enforces strict native desktop UX:
 * - No zoom (Ctrl+Wheel, Ctrl++, Ctrl+-, Ctrl+0, pinch zoom)
 * - No browser context menu
 * - No reload / devtools shortcuts in production (F5, Ctrl+R, F12)
 */
export function installNativeGuards(): () => void {
  const onWheel = (e: WheelEvent) => {
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault();
    }
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const key = e.key.toLowerCase();
    const ctrlOrMeta = e.ctrlKey || e.metaKey;

    if (ctrlOrMeta && (key === "+" || key === "-" || key === "=" || key === "0" || key === "_")) {
      e.preventDefault();
      return;
    }

    if (import.meta.env.PROD) {
      if (key === "f5" || key === "f12" || (ctrlOrMeta && key === "r")) {
        e.preventDefault();
        return;
      }
      if (ctrlOrMeta && e.shiftKey && (key === "i" || key === "j" || key === "c")) {
        e.preventDefault();
      }
    }
  };

  const onContextMenu = (e: MouseEvent) => {
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA") return;
    e.preventDefault();
  };

  const onDragStart = (e: DragEvent) => {
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === "IMG" || tag === "VIDEO" || tag === "A") {
      e.preventDefault();
    }
  };

  window.addEventListener("wheel", onWheel, { passive: false });
  window.addEventListener("keydown", onKeyDown, { capture: true });
  window.addEventListener("contextmenu", onContextMenu);
  window.addEventListener("dragstart", onDragStart);

  return () => {
    window.removeEventListener("wheel", onWheel);
    window.removeEventListener("keydown", onKeyDown, { capture: true });
    window.removeEventListener("contextmenu", onContextMenu);
    window.removeEventListener("dragstart", onDragStart);
  };
}
