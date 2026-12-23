import React from "react";
import { useShallow } from "zustand/react/shallow";
import { useGlassGlare } from "../../hooks/useGlassGlare";
import { useCockpitStore } from "../../store/useCockpitStore";
import { IconClose } from "../Icons";

export const DevSimulator: React.FC = () => {
  const {
    config,
    devSimulatorOpen,
    setDevSimulatorOpen,
    runSimulation,
    setProviderMode,
  } = useCockpitStore(
    useShallow((s) => ({
      config: s.config,
      devSimulatorOpen: s.devSimulatorOpen,
      setDevSimulatorOpen: s.setDevSimulatorOpen,
      runSimulation: s.runSimulation,
      setProviderMode: s.setProviderMode,
    }))
  );

  const glare = useGlassGlare();

  if (!devSimulatorOpen || config?.provider_mode !== "mock") {
    return null;
  }

  return (
    <aside
      className="dev-simulator liquid-glass"
      onMouseMove={glare.onMouseMove}
      onMouseLeave={glare.onMouseLeave}
      aria-label="Dev Simulator Drawer"
    >
      <div className="sim-header">
        <div>
          <div className="sim-title">Dev Simulator · Mock Engine</div>
          <div className="sim-sub">Zero-LLM pipeline stress tests (⌘⇧D)</div>
        </div>
        <button
          type="button"
          className="icon-mini-btn"
          onClick={() => setDevSimulatorOpen(false)}
          aria-label="Close simulator"
        >
          <IconClose size={14} />
        </button>
      </div>

      <div className="sim-actions">
        <button
          type="button"
          className="sim-btn tactile-press"
          onClick={() => runSimulation("neon_delegation")}
        >
          <span className="origin-badge origin-neon">Neon</span>
          <span>Simulate Neon Delegation</span>
        </button>

        <button
          type="button"
          className="sim-btn tactile-press"
          onClick={() => runSimulation("claude_delegation")}
        >
          <span className="origin-badge origin-claude">Claude</span>
          <span>Simulate Claude Delegation</span>
        </button>

        <button
          type="button"
          className="sim-btn tactile-press"
          onClick={() => runSimulation("dual_split")}
        >
          <span className="origin-badge origin-me">2x Live</span>
          <span>Fire Dual Split-View (2 Concurrent Runs)</span>
        </button>

        <button
          type="button"
          className="sim-btn tactile-press"
          onClick={() => runSimulation("tool_error")}
        >
          <span className="tool-exit fail">ERR</span>
          <span>Simulate Tool Execution &amp; Error State</span>
        </button>

        <button
          type="button"
          className="sim-btn tactile-press"
          onClick={() => {
            setDevSimulatorOpen(false);
            void setProviderMode("live");
          }}
        >
          <span className="kbd-chip">MLX</span>
          <span>Toggle Provider (Mock → Live)</span>
        </button>
      </div>
    </aside>
  );
};
