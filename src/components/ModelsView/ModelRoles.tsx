import React from "react";
import { useShallow } from "zustand/react/shallow";
import { reasoningChoices } from "../../lib/reasoning";
import { useCockpitStore } from "../../store/useCockpitStore";
import type { ModelInfo, ModelRole, Reasoning, RoleModel } from "../../types";

const CONTEXT_STEPS = [8192, 16384, 32768, 65536, 131072, 196608, 262144] as const;

function formatCtx(tokens: number): string {
  return `${Math.round(tokens / 1024)}K`;
}

const ROLES = [
  {
    key: "main_model",
    label: "Main model",
    hint: "For work that needs your best one. Agents get it unless they name another.",
    none: "Whatever is loaded",
  },
  {
    key: "bulk_model",
    label: "Fast model",
    hint: "For simple work on a lot of material. Agents ask for it as “bulk”.",
    none: "The main model",
  },
] as const;

const LEVELS: Record<Reasoning, string> = {
  off: "Doesn't think first",
  low: "Thinks a little",
  medium: "Thinks a fair amount",
  high: "Thinks hard",
};

/** What "automatic" does for agents' jobs. The backend decides it, in `roles::usual_level`. */
function automaticHint(role: (typeof ROLES)[number]["key"], model: ModelInfo | undefined) {
  const has = (option: string) => model?.reasoning_options.includes(option);
  if (role === "bulk_model") {
    return has("low") ? "Agents' jobs then think a little." : "Agents' jobs then don't think first.";
  }
  if (!has("low") || has("off") || has("none")) return "The model then decides for itself.";
  return has("medium")
    ? "This model always thinks, very long if nobody says so. Agents' jobs get its middle level."
    : "This model always thinks, so agents' jobs get the least it can do.";
}

/** Which model does what, so a newer one can take over in one place. */
export const ModelRoles: React.FC = () => {
  const { config, models } = useCockpitStore(
    useShallow((s) => ({ config: s.config, models: s.models }))
  );
  const updateConfig = useCockpitStore((s) => s.updateConfig);
  const toggleModelLoaded = useCockpitStore((s) => s.toggleModelLoaded);
  const reloadModel = useCockpitStore((s) => s.reloadModel);
  if (!config || models.length === 0) return null;
  const inUse = ROLES.map(({ key }) => config[key].now?.model);
  const usual = config.profiles[config.active_profile]?.default_context_length ?? 8192;
  /** The context a model gets when it is loaded, as in `GlassCore::context_for` */
  const contextFor = (model: ModelInfo) => {
    const chosen = ROLES.map(({ key }) => config[key].now)
      .filter((role) => role?.model === model.id)
      .map((role) => role?.context_length ?? 0);
    return Math.min(Math.max(...chosen) || usual, model.max_context_length);
  };

  return (
    <div className="stage-glass-card">
      <div className="stage-card-title">Models for Agents</div>
      <div className="role-grid">
        {ROLES.map(({ key, label, hint, none }) => {
          const { now, before }: ModelRole = config[key];
          // GLASSROOM itself keeps what the role had before
          const use = (next: RoleModel | null | ((now: RoleModel | null) => RoleModel | null)) =>
            void updateConfig((current) => {
              const role = current[key];
              return {
                [key]: { ...role, now: typeof next === "function" ? next(role.now) : next },
              };
            });
          const model = models.find((m) => m.id === now?.model);
          const levels = reasoningChoices(model);
          // Only a model that is still installed can be gone back to
          const previous = models.find((m) => m.id === before?.model && m.id !== now?.model);
          return (
            <div key={key} className="setting-row stacked">
              <span className="setting-text">
                <span className="setting-label">{label}</span>
                <span className="setting-hint">{hint}</span>
              </span>
              <select
                className="setting-input"
                aria-label={label}
                value={now?.model ?? ""}
                onChange={(e) => {
                  const id = e.target.value;
                  // The work stays the same, so the context does too, if the new model can take it
                  const most = models.find((m) => m.id === id)?.max_context_length ?? 0;
                  const context = now?.context_length ?? null;
                  const context_length = context !== null && context <= most ? context : null;
                  use(id ? { model: id, reasoning: null, context_length } : null);
                }}
              >
                <option value="">{none}</option>
                {now && !model && <option value={now.model}>{now.model} (not installed)</option>}
                {models.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.display_name}
                  </option>
                ))}
              </select>
              {now && levels.length > 0 && (
                <select
                  className="setting-input"
                  aria-label={`How much the ${label.toLowerCase()} thinks`}
                  value={now.reasoning ?? ""}
                  onChange={(e) => {
                    const reasoning = (e.target.value || null) as Reasoning | null;
                    // Only for the model this level was chosen for, which may just have changed
                    use((current) =>
                      current?.model === now.model ? { ...current, reasoning } : current
                    );
                  }}
                >
                  <option value="">Thinking: automatic</option>
                  {levels.map((level) => (
                    <option key={level} value={level}>
                      {LEVELS[level]}
                    </option>
                  ))}
                </select>
              )}
              {now && levels.length > 0 && !now.reasoning && (
                <span className="setting-hint">{automaticHint(key, model)}</span>
              )}
              {now && model && levels.length === 0 && (
                <span className="setting-hint">
                  {model.thinking_hidden
                    ? "LM Studio doesn't offer this model's thinking setting, so it may think long about simple jobs. The version from LM Studio's own catalogue should have it. A model of your own needs a model.yaml file."
                    : "This model has no thinking setting that LM Studio knows of."}
                </span>
              )}
              {now && model && (
                <select
                  className="setting-input"
                  aria-label={`Context size for ${label.toLowerCase()}`}
                  value={now.context_length ?? ""}
                  onChange={(e) => {
                    const context_length = e.target.value ? Number(e.target.value) : null;
                    use((current) =>
                      current?.model === now.model ? { ...current, context_length } : current
                    );
                  }}
                >
                  <option value="">
                    Context: as in Settings ({formatCtx(Math.min(usual, model.max_context_length))})
                  </option>
                  {CONTEXT_STEPS.filter((n) => n <= model.max_context_length).map((n) => (
                    <option key={n} value={n}>
                      Context: {formatCtx(n)} tokens
                    </option>
                  ))}
                </select>
              )}
              {model?.state === "loaded" && model.active_context_length !== contextFor(model) && (
                <div className="role-leftover">
                  <span className="setting-hint">
                    Loaded with {formatCtx(model.active_context_length)}. {formatCtx(contextFor(model))}{" "}
                    counts once it is loaded again.
                  </span>
                  <button
                    type="button"
                    className="kbd-chip"
                    onClick={() => void reloadModel(model.id, contextFor(model))}
                  >
                    Load again
                  </button>
                </div>
              )}
              {before && previous && (
                <div className="setting-actions">
                  <button type="button" className="kbd-chip" onClick={() => use(before)}>
                    Go back to {previous.display_name}
                  </button>
                </div>
              )}
              {previous?.state === "loaded" && !inUse.includes(previous.id) && (
                <div className="role-leftover">
                  <span className="setting-hint">{previous.display_name} is still loaded.</span>
                  <button
                    type="button"
                    className="kbd-chip"
                    onClick={() => void toggleModelLoaded(previous.id)}
                  >
                    Unload
                  </button>
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
};
