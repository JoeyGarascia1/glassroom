import { useCallback } from "react";

export function useGlassGlare() {
  const onMouseMove = useCallback((e: React.MouseEvent<HTMLElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    e.currentTarget.style.setProperty("--glare-x", `${x}px`);
    e.currentTarget.style.setProperty("--glare-y", `${y}px`);
    e.currentTarget.style.setProperty("--glare-opacity", "1");
  }, []);

  const onMouseLeave = useCallback((e: React.MouseEvent<HTMLElement>) => {
    e.currentTarget.style.setProperty("--glare-opacity", "0");
  }, []);

  return { onMouseMove, onMouseLeave };
}
