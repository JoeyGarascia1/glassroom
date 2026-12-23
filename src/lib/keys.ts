import type { KeyboardEvent } from "react";

/** Key handler for a row that acts as a button: Enter or Space on the row itself, never on a
 *  button inside it. */
export function onActivate(action: () => void) {
  return (e: KeyboardEvent) => {
    if (e.target !== e.currentTarget || (e.key !== "Enter" && e.key !== " ")) return;
    e.preventDefault();
    action();
  };
}
