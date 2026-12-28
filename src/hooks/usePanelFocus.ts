import { useEffect, useRef } from "react";

/** Moves the keyboard into a panel when it opens, and back to where it was when it closes. The
 *  panel needs `tabIndex={-1}`. */
export function usePanelFocus(open: boolean) {
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!open) return;
    const before = document.activeElement;
    panel.current?.focus();
    return () => {
      // Whoever closed it may have moved on already, such as into the message box
      const lost = !document.activeElement || document.activeElement === document.body;
      if (lost && before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }, [open]);
  return panel;
}
