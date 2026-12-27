import { useEffect, useRef, useState } from "react";
import { Check, Circle, History, Pause } from "lucide-react";
import { ipc } from "../lib/ipc";
import type { OverlayPayload } from "../types";

export function OverlayApp() {
  const [payload, setPayload] = useState<OverlayPayload | null>(null);
  const [phase, setPhase] = useState<"hidden" | "in" | "out">("hidden");
  const hideTimer = useRef<number | null>(null);
  const outTimer = useRef<number | null>(null);

  useEffect(() => {
    document.body.classList.add("overlay-mode");
    let unlisten: (() => void) | null = null;

    ipc
      .on<OverlayPayload>("overlay-notify", (msg) => {
        if (hideTimer.current) window.clearTimeout(hideTimer.current);
        if (outTimer.current) window.clearTimeout(outTimer.current);

        setPayload(msg);
        setPhase("in");
        void ipc.overlaySetVisible(true);

        outTimer.current = window.setTimeout(() => {
          setPhase("out");
        }, 2050);

        hideTimer.current = window.setTimeout(() => {
          setPhase("hidden");
          void ipc.overlaySetVisible(false);
        }, 2350);
      })
      .then((fn) => {
        unlisten = fn;
      });

    return () => {
      document.body.classList.remove("overlay-mode");
      if (unlisten) unlisten();
      if (hideTimer.current) window.clearTimeout(hideTimer.current);
      if (outTimer.current) window.clearTimeout(outTimer.current);
    };
  }, []);

  if (phase === "hidden" || !payload) {
    return null;
  }

  const icon =
    payload.kind === "rec_start" ? (
      <Circle size={15} fill="currentColor" style={{ color: "#F2B8B5" }} />
    ) : payload.kind === "rec_saved" ? (
      <Check size={16} style={{ color: "#9FE0A6" }} />
    ) : payload.kind === "buffer" ? (
      <Pause size={15} style={{ color: "#D0BCFF" }} />
    ) : (
      <History size={16} style={{ color: "#D0BCFF" }} />
    );

  return (
    <div className="flex h-full w-full items-center justify-end p-2">
      <div
        className={`flex items-center gap-3 rounded-[18px] border px-4 py-2.5 ${
          phase === "out" ? "anim-overlay-out" : "anim-overlay-in"
        }`}
        style={{
          backgroundColor: "rgba(29, 27, 32, 0.94)",
          borderColor: "rgba(208, 188, 255, 0.28)",
          boxShadow: "0 8px 24px rgba(0, 0, 0, 0.45)",
        }}
      >
        <div
          className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
          style={{ backgroundColor: "rgba(79, 55, 139, 0.72)" }}
        >
          {icon}
        </div>
        <div className="min-w-0">
          <div className="truncate text-[13.5px] font-semibold leading-tight text-[#F4EFF9]">
            {payload.title}
          </div>
          <div className="mt-0.5 truncate text-[12px] leading-tight text-[#CAC4D0]">
            {payload.subtitle}
          </div>
        </div>
      </div>
    </div>
  );
}
