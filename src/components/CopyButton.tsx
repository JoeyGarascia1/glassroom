import React, { useState } from "react";

/** Copies text and confirms it on the button itself. */
export const CopyButton: React.FC<{
  text: string | (() => string);
  label?: string;
  className?: string;
  title?: string;
}> = ({ text, label = "Copy", className = "kbd-chip", title }) => {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");

  const copy = async (e: React.MouseEvent) => {
    e.stopPropagation();
    try {
      await navigator.clipboard.writeText(typeof text === "function" ? text() : text);
      setState("copied");
    } catch {
      setState("failed");
    }
    window.setTimeout(() => setState("idle"), 1600);
  };

  return (
    <button type="button" className={className} title={title} onClick={copy}>
      {state === "copied" ? "Copied" : state === "failed" ? "Copy failed" : label}
    </button>
  );
};
