import React, { useLayoutEffect, useRef } from "react";
import { useCockpitStore } from "../store/useCockpitStore";
import { IconClose } from "./Icons";

type Keys = [keys: string, does: string];

const GROUPS: [string, Keys[]][] = [
  [
    "Writing",
    [
      ["↩", "Send. While an answer runs, send this next"],
      ["⇧↩", "New line"],
      ["↑", "Take back the message that waits, in an empty box"],
      ["⌘L", "Go to the message box"],
    ],
  ],
  [
    "Chats",
    [
      ["Esc", "Close what is open, or stop the answer"],
      ["⌘.", "Stop both halves of a split view"],
      ["⌘N", "New chat"],
      ["⌃⇥  ⌃⇧⇥", "Next or previous chat, or the other half"],
      ["⌘K", "Search chats and models"],
    ],
  ],
  [
    "Window",
    [
      ["⌃Space", "Talk, and again to send"],
      ["⌘\\", "Show or hide the list of chats in a narrow window"],
      ["⌘+  ⌘−  ⌘0", "Text size"],
      ["⌘,", "Settings"],
      ["⌘/", "This list"],
    ],
  ],
];

/** "Control+Alt+Space" as macOS writes it */
const macKeys = (shortcut: string) =>
  shortcut
    .replace(/Control\+?/, "⌃")
    .replace(/(Alt|Option)\+?/, "⌥")
    .replace(/Shift\+?/, "⇧")
    .replace(/(CommandOrControl|Command|Super|Cmd)\+?/, "⌘");

export const KeysPanel: React.FC = () => {
  const open = useCockpitStore((s) => s.keysOpen);
  return open ? <Panel /> : null;
};

const Panel: React.FC = () => {
  const setKeysOpen = useCockpitStore((s) => s.setKeysOpen);
  const config = useCockpitStore((s) => s.config);
  const ref = useRef<HTMLDialogElement | null>(null);

  // The browser keeps the focus inside and gives it back afterwards
  useLayoutEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);

  const anywhere: Keys[] = [];
  if (config?.summon_shortcut) anywhere.push([macKeys(config.summon_shortcut), "Show or hide GLASSROOM"]);
  if (config?.voice_shortcut) anywhere.push([macKeys(config.voice_shortcut), "Talk"]);
  const groups = anywhere.length ? [...GROUPS, ["From any app", anywhere] as const] : GROUPS;

  return (
    <dialog
      ref={ref}
      className="keys-panel"
      aria-label="All keys"
      onCancel={(e) => {
        e.preventDefault();
        setKeysOpen(false);
      }}
      // The dialog itself is only hit beside its content
      onClick={(e) => e.target === e.currentTarget && setKeysOpen(false)}
    >
      <div className="keys-panel-body">
        <header>
          <h2>All keys</h2>
          <button type="button" className="icon-mini-btn" aria-label="Close" onClick={() => setKeysOpen(false)}>
            <IconClose size={13} />
          </button>
        </header>
        {groups.map(([name, keys]) => (
          <section key={name}>
            <h3>{name}</h3>
            <dl>
              {keys.map(([key, does]) => (
                <div key={key}>
                  <dt>{does}</dt>
                  <dd>{key}</dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </dialog>
  );
};
