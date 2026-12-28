import React, { useEffect, useState } from "react";
import { useGlassGlare } from "../../hooks/useGlassGlare";
import { usePanelFocus } from "../../hooks/usePanelFocus";
import { defaultContext, neededGb } from "../../lib/memory";
import { api } from "../../api";
import { useCockpitStore } from "../../store/useCockpitStore";
import { IconClose, IconStream } from "../Icons";

const Sparkline: React.FC<{ values: number[]; color: string; unit: string }> = ({
  values,
  color,
  unit,
}) => {
  if (!values.length) {
    return (
      <div style={{ fontSize: 11, color: "var(--ink-muted)" }}>
        No historical telemetry yet
      </div>
    );
  }
  const min = Math.min(...values);
  const max = Math.max(...values);
  const span = Math.max(1, max - min);
  const width = 308;
  const height = 42;
  const pts = values
    .map((v, idx) => {
      const x = (idx / Math.max(1, values.length - 1)) * width;
      const y = height - 6 - ((v - min) / span) * (height - 12);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");

  return (
    <div>
      <svg width="100%" height={height} viewBox={`0 0 ${width} ${height}`}>
        <polyline
          fill="none"
          stroke={color}
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
          points={pts}
        />
      </svg>
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          fontSize: 11,
          color: "var(--ink-muted)",
          fontFamily: "var(--font-mono)",
        }}
      >
        <span>min {min}{unit}</span>
        <span>latest {values[values.length - 1]}{unit}</span>
        <span>max {max}{unit}</span>
      </div>
    </div>
  );
};

export const ModelInspector: React.FC = () => {
  const inspectedModelId = useCockpitStore((s) => s.inspectedModelId);
  const models = useCockpitStore((s) => s.models);
  const config = useCockpitStore((s) => s.config);
  const openInspector = useCockpitStore((s) => s.openInspector);
  const toggleModelLoaded = useCockpitStore((s) => s.toggleModelLoaded);
  const reloadModel = useCockpitStore((s) => s.reloadModel);
  const startNewChat = useCockpitStore((s) => s.startNewChat);
  const showToast = useCockpitStore((s) => s.showToast);

  const glare = useGlassGlare();
  const model = models.find((m) => m.id === inspectedModelId) ?? null;
  const panel = usePanelFocus(model !== null);
  const [ctxDraft, setCtxDraft] = useState<number>(32768);

  useEffect(() => {
    if (model) {
      // 0 means the model isn't loaded, so start from what a normal load would use
      setCtxDraft(model.active_context_length || defaultContext(model, config));
    }
  }, [model?.id, model?.active_context_length]);

  if (!model) return null;

  const isLoaded = model.state === "loaded";
  const isBusy = model.state === "loading" || model.state === "unloading";

  return (
    <>
      <div
        className="inspector-backdrop"
        onClick={() => openInspector(null)}
        aria-hidden="true"
      />
      <aside
        ref={panel}
        tabIndex={-1}
        className="inspector-drawer liquid-glass"
        onMouseMove={glare.onMouseMove}
        onMouseLeave={glare.onMouseLeave}
        aria-label="Model Inspector"
      >
        <div className="inspector-header">
          <div>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span className={`model-family-badge ${model.family}`}>
                {model.family.slice(0, 1).toUpperCase()}
              </span>
              <div>
                <h2 style={{ fontSize: 16, fontWeight: 600, letterSpacing: "-0.02em" }}>
                  {model.display_name}
                </h2>
                <div style={{ fontSize: 11, color: "var(--ink-muted)", fontFamily: "var(--font-mono)" }}>
                  {model.id}
                </div>
              </div>
            </div>
          </div>

          <button
            type="button"
            className="icon-mini-btn"
            onClick={() => openInspector(null)}
            aria-label="Close inspector"
          >
            <IconClose size={15} />
          </button>
        </div>

        {/* Live Load Toggle Row */}
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            padding: "10px 12px",
            borderRadius: 12,
            background: "var(--bg-subtle)",
            border: "1px solid var(--border-hairline)",
          }}
        >
          <div>
            <div style={{ fontSize: 12, fontWeight: 600 }}>
              {isLoaded
                ? "Loaded in Unified Memory"
                : model.state === "loading"
                  ? "Loading into memory..."
                  : "Unloaded (On Disk)"}
            </div>
            <div style={{ fontSize: 11, color: "var(--ink-muted)" }}>
              {isLoaded
                ? `${model.loaded_vram_gb.toFixed(1)} GB active · ${model.active_context_length.toLocaleString()} ctx${model.instance_ids.length > 1 ? ` · ${model.instance_ids.length} copies` : ""}`
                : `Needs about ${neededGb(model, ctxDraft)} GB with this context${model.parallel_jobs > 1 ? ` in ${model.parallel_jobs} chats at once` : ""}${model.layout_known ? "" : ", estimated from its size"}`}
            </div>
            {isLoaded && model.reported_context_length > 0 && (
              <div style={{ fontSize: 11, color: "var(--ink-muted)" }}>
                LM Studio loaded it with {model.reported_context_length.toLocaleString()}. GLASSROOM
                doesn&apos;t use the rest, because it may not fit in memory.
              </div>
            )}
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={isLoaded}
            aria-label={`Keep ${model.display_name} loaded`}
            disabled={isBusy}
            className={`pill-toggle ${isLoaded ? "on" : ""} ${isBusy ? "busy" : ""}`}
            onClick={() => toggleModelLoaded(model.id, ctxDraft)}
          />
        </div>

        {/* Technical Spec Grid */}
        <div className="inspector-spec-grid">
          <div className="spec-cell">
            <div className="spec-cell-label">Architecture</div>
            <div className="spec-cell-val">{model.architecture}</div>
          </div>
          <div className="spec-cell">
            <div className="spec-cell-label">Quantization</div>
            <div className="spec-cell-val">{model.quantization}</div>
          </div>
          <div className="spec-cell">
            <div className="spec-cell-label">Avg Throughput</div>
            <div className="spec-cell-val" style={{ color: "var(--accent-sage)" }}>
              {model.avg_tok_per_sec.toFixed(1)} tok/s
            </div>
          </div>
          <div className="spec-cell">
            <div className="spec-cell-label">Avg TTFT · Runs</div>
            <div className="spec-cell-val">
              {model.avg_ttft_ms} ms · {model.total_runs}
            </div>
          </div>
        </div>

        {/* Context Length Slider */}
        <div className="slider-card">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <span className="spec-cell-label">Context Window</span>
            <span style={{ fontFamily: "var(--font-mono)", fontSize: 11.5, fontWeight: 600 }}>
              {ctxDraft.toLocaleString()} / {model.max_context_length.toLocaleString()}
            </span>
          </div>
          <input
            type="range"
            className="ctx-slider"
            aria-label="Context length"
            min={Math.min(4096, model.max_context_length)}
            max={model.max_context_length}
            step={4096}
            value={ctxDraft}
            onChange={(e) => setCtxDraft(Number(e.target.value))}
          />
          {isLoaded && ctxDraft !== model.active_context_length && (
            <div className="ctx-reload">
              <span>
                Needs about {neededGb(model, ctxDraft)} GB. Loading it again stops answers that run
                on it.
              </span>
              <button
                type="button"
                className="pane-action-btn tactile-press"
                onClick={() => void reloadModel(model.id, ctxDraft)}
              >
                Reload with {ctxDraft.toLocaleString()}
              </button>
            </div>
          )}
          <div style={{ display: "flex", gap: 6 }}>
            {model.supports_reasoning && <span className="kbd-chip">Reasoning</span>}
            {model.supports_tools && <span className="kbd-chip">Tool Calling</span>}
            <span className="kbd-chip">{model.format.toUpperCase()}</span>
          </div>
        </div>

        {/* Historical Telemetry Sparklines */}
        <div className="scroll-hidden" style={{ flex: 1, display: "flex", flexDirection: "column", gap: 10 }}>
          <div className="slider-card">
            <span className="spec-cell-label">Throughput History (tok/s)</span>
            <Sparkline values={model.tok_history} color="var(--accent-sage)" unit=" t/s" />
          </div>
          <div className="slider-card">
            <span className="spec-cell-label">Time to First Token (TTFT)</span>
            <Sparkline values={model.ttft_history_ms} color="var(--accent-amber)" unit=" ms" />
          </div>
        </div>

        {config?.provider_mode !== "mock" && (
          <button
            type="button"
            className="kbd-chip"
            title="To delete the model, move its folder to the Trash"
            onClick={() => void api.showModelInFinder(model.id).catch((err) => showToast(String(err)))}
          >
            Show in Finder
          </button>
        )}

        {/* Primary CTA */}
        <button
          type="button"
          className="primary-cta-btn"
          onClick={async () => {
            // Stay here when the load is refused; the reason is already on screen
            const load = model.state === "unloaded";
            if (load && !(await toggleModelLoaded(model.id, ctxDraft))) return;
            startNewChat(null, model.id);
            openInspector(null);
            showToast(
              load
                ? `Loading ${model.display_name}. You can already write your message.`
                : `New chat with ${model.display_name}`
            );
          }}
        >
          <IconStream size={15} />
          <span>Start New Chat with {model.display_name}</span>
        </button>
      </aside>
    </>
  );
};
