import React, { useEffect, useMemo } from "react";
import { useShallow } from "zustand/react/shallow";
import { useGlassGlare } from "../../hooks/useGlassGlare";
import { useCockpitStore } from "../../store/useCockpitStore";
import { IconClose, IconRefresh } from "../Icons";

export const MemoryPopover: React.FC = () => {
  const {
    memory,
    memoryPopoverOpen,
    memoryBreakdown,
    setMemoryPopoverOpen,
    refreshMemoryBreakdown,
    toggleModelLoaded,
  } = useCockpitStore(
    useShallow((s) => ({
      memory: s.memory,
      memoryPopoverOpen: s.memoryPopoverOpen,
      memoryBreakdown: s.memoryBreakdown,
      setMemoryPopoverOpen: s.setMemoryPopoverOpen,
      refreshMemoryBreakdown: s.refreshMemoryBreakdown,
      toggleModelLoaded: s.toggleModelLoaded,
    }))
  );

  const glare = useGlassGlare();

  // Auto-refresh live host process utilizers every 2.5s while the popover is open
  useEffect(() => {
    if (!memoryPopoverOpen) return;
    void refreshMemoryBreakdown();
    const id = window.setInterval(() => {
      if (!document.hidden) void refreshMemoryBreakdown();
    }, 2500);
    return () => window.clearInterval(id);
  }, [memoryPopoverOpen, refreshMemoryBreakdown]);

  const snap = memoryBreakdown?.snapshot ?? memory;
  const tone =
    snap?.pressure_level === "critical"
      ? "crit"
      : snap?.pressure_level === "warn"
        ? "warn"
        : "ok";

  const graph = useMemo(() => {
    const pts = snap?.pressure_history?.length ? snap.pressure_history : [24, 24];
    const W = 320;
    const H = 64;
    const coords = pts.map((v, idx) => {
      const x = (idx / Math.max(1, pts.length - 1)) * W;
      const clamped = Math.max(5, Math.min(100, v));
      const y = H - 1 - (clamped / 100) * (H - 8);
      return { x, y };
    });
    const lineD = coords
      .map((p, i) => `${i === 0 ? "M" : "L"}${p.x.toFixed(1)},${p.y.toFixed(1)}`)
      .join(" ");
    const areaD = `${lineD} L${W},${H} L0,${H} Z`;
    const lastY = coords[coords.length - 1]?.y ?? H - 8;
    return { W, H, lineD, areaD, lastY };
  }, [snap?.pressure_history]);

  if (!memoryPopoverOpen || !snap) return null;

  const loadedModels = memoryBreakdown?.loaded_models ?? [];
  const topApps = memoryBreakdown?.top_apps ?? [];
  const maxAppGb = Math.max(0.5, ...topApps.map((a) => a.memory_gb));

  return (
    <div
      className="memory-popover liquid-glass"
      onMouseMove={glare.onMouseMove}
      onMouseLeave={glare.onMouseLeave}
      role="dialog"
      aria-label="Memory Pressure & Top Utilizers"
    >
      <div className="vp-header">
        <div>
          <div style={{ display: "flex", alignItems: "center", gap: 7 }}>
            <span className="vp-title">Memory Pressure</span>
            <span className={`pressure-state-label tone-${tone}`}>
              {tone === "crit" ? "Critical" : tone === "warn" ? "Elevated" : "Nominal"} · {Math.round(snap.pressure_pct)}%
            </span>
          </div>
          <div className="vp-sub">
            {snap.is_mock_budget
              ? `Simulated 128 GB M5 Max · Live Host: ${snap.host_used_gb.toFixed(1)} / ${snap.host_total_gb.toFixed(0)} GB`
              : `Live macOS Activity Monitor · ${snap.used_gb.toFixed(1)} / ${snap.total_system_gb.toFixed(0)} GB used`}
          </div>
        </div>

        <div style={{ display: "flex", gap: 4 }}>
          <button
            type="button"
            className="icon-mini-btn"
            title="Refresh processes"
            onClick={() => void refreshMemoryBreakdown()}
          >
            <IconRefresh size={12} />
          </button>
          <button
            type="button"
            className="icon-mini-btn"
            onClick={() => setMemoryPopoverOpen(false)}
            aria-label="Close memory popover"
          >
            <IconClose size={13} />
          </button>
        </div>
      </div>

      {/* Expanded Apple Activity Monitor Graph */}
      <div className={`memory-pressure-well expanded tone-${tone}`}>
        <svg
          className="memory-pressure-svg"
          viewBox={`0 0 ${graph.W} ${graph.H}`}
          preserveAspectRatio="none"
        >
          <defs>
            <linearGradient id="memPressurePopGrad" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--pressure-grad-top)" />
              <stop offset="100%" stopColor="var(--pressure-grad-bot)" />
            </linearGradient>
          </defs>
          <line x1="0" y1="21" x2="320" y2="21" className="mp-grid-line" strokeDasharray="2 3" />
          <line x1="0" y1="42" x2="320" y2="42" className="mp-grid-line" strokeDasharray="2 3" />
          <line x1="80" y1="0" x2="80" y2="64" className="mp-grid-line" />
          <line x1="160" y1="0" x2="160" y2="64" className="mp-grid-line" />
          <line x1="240" y1="0" x2="240" y2="64" className="mp-grid-line" />
          <line x1="0" y1="63.5" x2="320" y2="63.5" className="mp-baseline" />
          <path d={graph.areaD} fill="url(#memPressurePopGrad)" />
          <path d={graph.lineD} fill="none" className="mp-stroke" vectorEffect="non-scaling-stroke" />
          <circle cx={graph.W - 2} cy={graph.lastY} r="2.8" className="mp-head-dot" />
        </svg>
      </div>

      {/* Activity Monitor Stat Grid */}
      <div className="mp-stats-grid">
        <div className="mp-stat-cell">
          <span className="mp-stat-k">Free for Models</span>
          <span className="mp-stat-v" style={{ color: "var(--accent-sage)" }}>
            {snap.free_for_models_gb.toFixed(1)} GB
          </span>
        </div>
        <div className="mp-stat-cell">
          <span className="mp-stat-k">Host Used</span>
          <span className="mp-stat-v">
            {snap.host_used_gb.toFixed(1)} / {snap.host_total_gb.toFixed(0)} GB
          </span>
        </div>
        <div className="mp-stat-cell">
          <span className="mp-stat-k">App / Wired</span>
          <span className="mp-stat-v">
            {snap.app_memory_gb.toFixed(1)} / {snap.wired_memory_gb.toFixed(1)} GB
          </span>
        </div>
        <div className="mp-stat-cell">
          <span className="mp-stat-k">Compressed / Swap</span>
          <span className="mp-stat-v">
            {snap.compressed_gb.toFixed(1)} / {snap.swap_used_gb.toFixed(1)} GB
          </span>
        </div>
      </div>

      {/* Loaded Local Models (with 1-click Unload to free RAM) */}
      {loadedModels.length > 0 && (
        <div className="mp-section">
          <div className="section-label">Loaded Local Models</div>
          <div className="mp-util-list">
            {loadedModels.map((m) => (
              <div key={m.model_id ?? m.name} className="mp-util-row">
                <span className="mp-util-name">{m.name}</span>
                <span className="mp-util-gb">{m.memory_gb.toFixed(1)} GB</span>
                {m.model_id && (
                  <button
                    type="button"
                    className="kbd-chip"
                    onClick={async () => {
                      await toggleModelLoaded(m.model_id!);
                      await refreshMemoryBreakdown();
                    }}
                  >
                    Unload
                  </button>
                )}
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Real Live Top macOS Memory Utilizers */}
      <div className="mp-section">
        <div className="section-label">Top macOS Memory Utilizers (Live Host)</div>
        <div className="mp-util-list scroll-hidden" style={{ maxHeight: 175 }}>
          {topApps.map((app) => {
            const barW = Math.max(6, Math.round((app.memory_gb / maxAppGb) * 100));
            return (
              <div key={app.name} className="mp-util-row">
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div className="mp-util-top">
                    <span className="mp-util-name">
                      {app.name}
                      {app.process_count > 1 && (
                        <span className="mp-proc-count"> ({app.process_count})</span>
                      )}
                    </span>
                    <span className="mp-util-gb">
                      {app.memory_gb >= 1
                        ? `${app.memory_gb.toFixed(2)} GB`
                        : `${Math.round(app.memory_gb * 1024)} MB`}
                    </span>
                  </div>
                  <div className="mp-util-bar-track">
                    <div className="mp-util-bar-fill" style={{ width: `${barW}%` }} />
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
};
