import React, { useEffect, useMemo, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { onActivate } from "../../lib/keys";
import { defaultContext, neededGb } from "../../lib/memory";
import { pinnedModels, useCockpitStore } from "../../store/useCockpitStore";
import { IconClose, IconPin, IconRefresh, IconSearch } from "../Icons";
import { ModelRoles } from "./ModelRoles";
import { TestSetView } from "./TestSetView";

function formatDownloads(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return String(n);
}

export const ModelsView: React.FC = () => {
  const {
    config,
    models,
    memory,
    openInspector,
    toggleModelLoaded,
    shopModels,
    shopSource,
    shopQuery,
    shopLoading,
    downloads,
    setShopSource,
    setShopQuery,
    fetchModelShop,
    downloadShopModel,
    engineHealth,
    modelsPending,
    pinnedModelIds,
    togglePinModel,
    subTab,
    setSubTab,
  } = useCockpitStore(
    useShallow((s) => ({
      config: s.config,
      models: s.models,
      memory: s.memory,
      openInspector: s.openInspector,
      toggleModelLoaded: s.toggleModelLoaded,
      shopModels: s.shopModels,
      shopSource: s.shopSource,
      shopQuery: s.shopQuery,
      shopLoading: s.shopLoading,
      downloads: s.downloads,
      setShopSource: s.setShopSource,
      setShopQuery: s.setShopQuery,
      fetchModelShop: s.fetchModelShop,
      downloadShopModel: s.downloadShopModel,
      engineHealth: s.engineHealth,
      modelsPending: s.modelsPending,
      pinnedModelIds: s.pinnedModelIds,
      togglePinModel: s.togglePinModel,
      subTab: s.modelsTab,
      setSubTab: s.setModelsTab,
    }))
  );

  // Live keystroke search: fires immediately on source switch or clear, and after 240ms debounce while typing
  useEffect(() => {
    if (subTab !== "shop") return;
    const delay = shopQuery.trim().length === 0 ? 0 : 240;
    const timer = window.setTimeout(() => {
      void fetchModelShop(shopSource, shopQuery);
    }, delay);
    return () => window.clearTimeout(timer);
  }, [subTab, shopSource, shopQuery, fetchModelShop]);

  const [shopSort, setShopSort] = useState<"popular" | "newest">("popular");

  // Instant multi-word client-side narrowing + Popular/Newest sort while live HF query is in flight
  const visibleShopModels = useMemo(() => {
    const tokens = shopQuery
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);
    const filtered =
      tokens.length === 0
        ? shopModels
        : shopModels.filter((m) => {
            const hay = `${m.display_name} ${m.id} ${m.summary} ${m.quantization}`.toLowerCase();
            return tokens.every((tok) => hay.includes(tok));
          });
    if (shopSort === "newest") {
      return [...filtered].sort((a, b) =>
        (b.created_at ?? "").localeCompare(a.created_at ?? "")
      );
    }
    return filtered;
  }, [shopModels, shopQuery, shopSort]);

  const pins = pinnedModels({ models, pinnedModelIds, config });
  const freeForModels = memory?.free_for_models_gb ?? 0;
  const totalRam = memory?.total_system_gb ?? 8;
  const profile = config?.profiles[config.active_profile];
  const inMemory = models.filter((m) => m.state !== "unloaded").length;
  const limit = profile?.max_concurrent_models ?? 1;
  const limitReached = inMemory >= limit && !profile?.auto_unload_on_switch;

  return (
    <div className="stage-content scroll-hidden">
      <div className="models-view-shell">
        <div className="models-view-header">
          <div>
            <h1 className="hero-title" style={{ fontSize: 24 }}>
              Models
            </h1>
            <div style={{ fontSize: 12, color: "var(--ink-secondary)", marginTop: 2 }}>
              {freeForModels.toFixed(1)} GB of {totalRam.toFixed(0)} GB is free for models
            </div>
          </div>

          <div className="models-subtab-switch" role="tablist">
            <button
              type="button"
              role="tab"
              aria-selected={subTab === "installed"}
              className={`models-subtab-btn ${subTab === "installed" ? "active" : ""}`}
              onClick={() => setSubTab("installed")}
            >
              Installed ({models.length})
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={subTab === "shop"}
              className={`models-subtab-btn ${subTab === "shop" ? "active" : ""}`}
              onClick={() => setSubTab("shop")}
            >
              Model Shop
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={subTab === "tests"}
              className={`models-subtab-btn ${subTab === "tests" ? "active" : ""}`}
              onClick={() => setSubTab("tests")}
            >
              Test Set
            </button>
          </div>
        </div>

        {subTab === "installed" && <ModelRoles />}
        {subTab === "tests" ? (
          <TestSetView />
        ) : subTab === "installed" ? (
          models.length === 0 ? (
            <div className="fe-empty-card">
              {engineHealth === "healthy" && modelsPending ? (
                "Looking for your models..."
              ) : engineHealth === "healthy" ? (
                <>
                  No model is installed yet. Get one in the <strong>Model Shop</strong> above.
                </>
              ) : (
                "LM Studio isn't running, so GLASSROOM can't see its models."
              )}
            </div>
          ) : (
          <div className="stage-cards-grid">
            {models.map((m) => {
              const isLoaded = m.state === "loaded";
              const needsGb = neededGb(m, defaultContext(m, config));
              const fitsNow = isLoaded || needsGb <= freeForModels;
              return (
                <div
                  key={m.id}
                  className="stage-glass-card"
                  role="button"
                  tabIndex={0}
                  onClick={() => openInspector(m.id)}
                  onKeyDown={onActivate(() => openInspector(m.id))}
                >
                  <div className="stage-card-top">
                    <span className="stage-card-title">{m.display_name}</span>
                    <button
                      type="button"
                      className="model-card-pin-btn"
                      aria-pressed={pins.includes(m.id)}
                      aria-label={`Pin ${m.display_name} to the sidebar`}
                      title={pins.includes(m.id) ? "Remove from the sidebar" : "Pin to the sidebar"}
                      onClick={(e) => {
                        e.stopPropagation();
                        togglePinModel(m.id);
                      }}
                    >
                      <IconPin size={13} filled={pins.includes(m.id)} />
                    </button>
                    <button
                      type="button"
                      role="switch"
                      aria-checked={isLoaded}
                      aria-label={`Keep ${m.display_name} loaded`}
                      disabled={m.state === "loading" || m.state === "unloading"}
                      className={`pill-toggle ${isLoaded ? "on" : ""} ${m.state === "loading" ? "busy" : ""}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        void toggleModelLoaded(m.id);
                      }}
                    />
                  </div>
                  <div className="stage-card-desc">
                    {m.architecture} · {m.quantization} · {m.size_gb.toFixed(1)} GB
                  </div>
                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 6 }}>
                    {m.avg_tok_per_sec > 0 && (
                      <span className="kbd-chip">{m.avg_tok_per_sec.toFixed(1)} tok/s</span>
                    )}
                    <span className="kbd-chip">
                      {(m.max_context_length / 1024).toFixed(0)}K ctx
                    </span>
                    {!isLoaded && (
                      <span
                        className={`fit-badge ${!fitsNow ? "blocked" : limitReached ? "warn" : "fits"}`}
                        title={
                          fitsNow && limitReached
                            ? `Models loaded at once: ${inMemory}, and your limit is ${limit}`
                            : `Needs about ${needsGb} GB, and ${freeForModels.toFixed(1)} GB is free`
                        }
                      >
                        {!fitsNow
                          ? `Needs ${needsGb} GB`
                          : limitReached
                            ? "Unload one first"
                            : "Fits"}
                      </span>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
          )
        ) : (
          <div className="shop-container">
            {/* Shop Source Switch + Live Search */}
            <div className="shop-toolbar">
              <div className="shop-sources">
                {(
                  [
                    ["lmstudio-community", "LM Studio"],
                    ["mlx-community", "Apple MLX"],
                    ["huggingface", "Hugging Face"],
                  ] as const
                ).map(([src, label]) => (
                  <button
                    key={src}
                    type="button"
                    className={`shop-source-pill ${shopSource === src ? "active" : ""}`}
                    onClick={() => setShopSource(src)}
                  >
                    {label}
                  </button>
                ))}
              </div>

              <form
                className="shop-search-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  void fetchModelShop(shopSource, shopQuery);
                }}
              >
                <span className="sidebar-search-icon">
                  <IconSearch size={13} />
                </span>
                <input
                  type="text"
                  className="sidebar-search-input"
                  placeholder="Type to search Qwen, Gemma, Mistral, DeepSeek, Llama..."
                  value={shopQuery}
                  onChange={(e) => setShopQuery(e.target.value)}
                />
                {shopQuery && (
                  <button
                    type="button"
                    className="pane-action-btn ghost"
                    title="Clear search"
                    onClick={() => setShopQuery("")}
                  >
                    <IconClose size={12} />
                  </button>
                )}
                <button
                  type="button"
                  className={`pane-action-btn ${shopSort === "newest" ? "active" : ""}`}
                  title="Toggle sort between most downloaded and newest"
                  onClick={() => setShopSort(shopSort === "popular" ? "newest" : "popular")}
                >
                  {shopSort === "newest" ? "Newest" : "Popular"}
                </button>
                <button
                  type="submit"
                  className="pane-action-btn"
                  title="Refresh live Hugging Face results"
                >
                  <IconRefresh size={12} className={shopLoading ? "radial-ring spinning" : ""} />
                </button>
              </form>
            </div>

            {shopLoading && visibleShopModels.length === 0 ? (
              <div className="fe-empty-card">
                Searching {shopSource}
                {shopQuery.trim() ? ` for "${shopQuery.trim()}"` : ""}...
              </div>
            ) : visibleShopModels.length === 0 ? (
              <div className="fe-empty-card">
                No models matching "{shopQuery.trim()}" in {shopSource}. Try switching to Apple MLX or Hugging Face.
              </div>
            ) : (
              <div className="stage-cards-grid">
                {visibleShopModels.map((item) => {
                  const dl = downloads[item.id];
                  const alreadyInstalled =
                    dl?.status === "completed" || models.some((m) => m.id === item.id);
                  const fitsTotal = item.estimated_size_gb + 1.0 <= totalRam * 0.78;
                  const fitsFree = item.estimated_size_gb + 0.8 <= freeForModels;
                  const isDownloading = dl?.status === "downloading" || dl?.status === "paused";
                  const pct =
                    dl && dl.total_bytes > 0
                      ? Math.min(100, (dl.downloaded_bytes / dl.total_bytes) * 100)
                      : null;

                  return (
                    <div key={item.id} className="stage-glass-card">
                      <div className="stage-card-top">
                        <span className="stage-card-title" title={item.id}>
                          {item.display_name}
                        </span>
                        <span
                          className={`fit-badge ${fitsFree ? "fits" : fitsTotal ? "warn" : "blocked"}`}
                          title={item.size_is_exact ? "Exact size from Hugging Face storage" : "Estimated from model name"}
                        >
                          {(() => {
                            const sz = `${item.size_is_exact === false ? "~" : ""}${item.estimated_size_gb.toFixed(1)} GB`;
                            return fitsFree
                              ? `Fits · ${sz}`
                              : fitsTotal
                                ? `Unload to fit · ${sz}`
                                : `Too large · ${sz}`;
                          })()}
                        </span>
                      </div>

                      <div
                        className="stage-card-desc"
                        style={{ fontFamily: "var(--font-mono)", fontSize: 11 }}
                      >
                        {item.id}
                      </div>
                      <div className="stage-card-desc">{item.summary}</div>

                      <div className="shop-card-footer">
                        <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                          <span className="kbd-chip">{item.quantization}</span>
                          <span className="kbd-chip">↓ {formatDownloads(item.downloads)}</span>
                          <span className="kbd-chip">♥ {item.likes}</span>
                        </div>

                        <button
                          type="button"
                          className="pane-action-btn tactile-press"
                          disabled={alreadyInstalled || isDownloading}
                          onClick={() => void downloadShopModel(item)}
                        >
                          {alreadyInstalled
                            ? "Installed"
                            : isDownloading
                              ? dl.status === "paused"
                                ? "Paused"
                                : pct === null
                                  ? "Starting..."
                                  : `${Math.floor(pct)}%`
                              : dl?.status === "failed"
                                ? "Retry"
                                : "Download"}
                        </button>
                      </div>
                      {isDownloading && (
                        <div className="shop-progress">
                          <div className="shop-progress-track">
                            <div className="shop-progress-fill" style={{ width: `${pct ?? 0}%` }} />
                          </div>
                          <span>
                            {dl.total_bytes > 0
                              ? `${(dl.downloaded_bytes / 1e9).toFixed(1)} of ${(dl.total_bytes / 1e9).toFixed(1)} GB`
                              : "Asking LM Studio..."}
                          </span>
                        </div>
                      )}
                      {dl?.status === "failed" && (
                        <div className="setting-hint error">{dl.error ?? "Download failed"}</div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
};
