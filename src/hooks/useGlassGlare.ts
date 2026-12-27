import { useCallback, useEffect, useRef } from "react";

export function useGlassGlare() {
  const rectRef = useRef<DOMRect | null>(null);
  const rafRef = useRef<number | null>(null);
  const pendingRef = useRef<{ el: HTMLElement; x: number; y: number } | null>(null);

  useEffect(() => {
    return () => {
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
    };
  }, []);

  const onMouseEnter = useCallback((e: React.MouseEvent<HTMLElement>) => {
    rectRef.current = e.currentTarget.getBoundingClientRect();
  }, []);

  const onMouseMove = useCallback((e: React.MouseEvent<HTMLElement>) => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const el = e.currentTarget;
    const rect = rectRef.current ?? el.getBoundingClientRect();
    rectRef.current = rect;
    pendingRef.current = { el, x: e.clientX - rect.left, y: e.clientY - rect.top };
    if (rafRef.current === null) {
      rafRef.current = requestAnimationFrame(() => {
        rafRef.current = null;
        const p = pendingRef.current;
        if (!p) return;
        p.el.style.setProperty("--glare-x", `${p.x}px`);
        p.el.style.setProperty("--glare-y", `${p.y}px`);
        p.el.style.setProperty("--glare-opacity", "1");
      });
    }
  }, []);

  const onMouseLeave = useCallback((e: React.MouseEvent<HTMLElement>) => {
    rectRef.current = null;
    pendingRef.current = null;
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    e.currentTarget.style.setProperty("--glare-opacity", "0");
  }, []);

  return { onMouseEnter, onMouseMove, onMouseLeave };
}
