import React, { useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../../api";
import { useCockpitStore } from "../../store/useCockpitStore";
import { ComposerDock } from "../ComposerDock/ComposerDock";

// Straight to the file, because LM Studio's download page shows its other app, Bionic, first
const LM_STUDIO_DOWNLOAD = "https://lmstudio.ai/download/latest/darwin/arm64";

const Notice: React.FC<{ title: string; text: string; children: React.ReactNode }> = ({
  title,
  text,
  children,
}) => (
  <div className="stage-notice">
    <div>
      <div className="stage-card-title">{title}</div>
      <div className="stage-card-desc">{text}</div>
    </div>
    <div className="setting-actions">{children}</div>
  </div>
);

/** A new chat: one question and the message box. Below it, only what stands in the way of an answer. */
export const StartPage: React.FC = () => {
  const { models, modelsPending, config, lmsEnv, engineHealth, engineDetail } = useCockpitStore(
    useShallow((s) => ({
      models: s.models,
      modelsPending: s.modelsPending,
      config: s.config,
      lmsEnv: s.lmsEnv,
      engineHealth: s.engineHealth,
      engineDetail: s.engineDetail,
    }))
  );
  const wakeEngine = useCockpitStore((s) => s.wakeEngine);
  const setProviderMode = useCockpitStore((s) => s.setProviderMode);
  const setModelsTab = useCockpitStore((s) => s.setModelsTab);
  const setActiveTab = useCockpitStore((s) => s.setActiveTab);
  const [waking, setWaking] = useState(false);

  const live = config?.provider_mode === "live";
  const mock = config?.provider_mode === "mock";
  const loaded = models.filter((m) => m.state === "loaded").map((m) => m.display_name);
  // The two things a new user needs before a first chat
  const needsLmStudio = mock && config.auto_live && lmsEnv !== null && !lmsEnv.lms_path;
  const needsModel = live && engineHealth === "healthy" && !models.length && !modelsPending;
  const noEngine = live && engineHealth !== "healthy";
  const starting = waking || engineHealth === "waking_engine";

  return (
    <div className="stage-content scroll-hidden">
      <div className="start-page">
        <h1 className="hero-title">What should your Mac work on?</h1>
        <p className="hero-subtitle">
          {loaded.length > 0 && !noEngine
            ? `${loaded.join(" and ")} ${loaded.length > 1 ? "are" : "is"} loaded and ready.`
            : noEngine || needsModel || needsLmStudio
              ? "Runs AI models on this Mac, for you and for your other AI apps."
              : modelsPending
                ? "Looking for your models..."
                : "No model is loaded. The one you choose loads by itself when you send."}
        </p>

        <ComposerDock inPage />

        {noEngine && (
          <Notice
            title={
              starting
                ? "Starting LM Studio..."
                : lmsEnv?.lms_path
                  ? "LM Studio isn't running"
                  : "LM Studio isn't installed"
            }
            text={engineDetail}
          >
            {!lmsEnv?.lms_path && (
              <button
                type="button"
                className="pane-action-btn"
                onClick={() => void api.openExternalUrl(LM_STUDIO_DOWNLOAD)}
              >
                Get LM Studio
              </button>
            )}
            <button
              type="button"
              className="pane-action-btn"
              disabled={starting}
              onClick={() => {
                setWaking(true);
                void wakeEngine().finally(() => setWaking(false));
              }}
            >
              {lmsEnv?.lms_path ? "Start LM Studio" : "Try again"}
            </button>
          </Notice>
        )}

        {needsModel && (
          <Notice
            title="Next, get a model"
            text="The Model Shop shows which ones fit in this Mac's memory."
          >
            <button
              type="button"
              className="pane-action-btn"
              onClick={() => {
                setModelsTab("shop");
                setActiveTab("models");
              }}
            >
              Open the Model Shop
            </button>
          </Notice>
        )}

        {needsLmStudio && (
          <Notice
            title="First, install LM Studio"
            text="It runs the models. Open it once after installing it, and GLASSROOM connects to it by itself. Until then, every reply here is invented."
          >
            <button
              type="button"
              className="pane-action-btn"
              onClick={() => void api.openExternalUrl(LM_STUDIO_DOWNLOAD)}
            >
              Get LM Studio
            </button>
          </Notice>
        )}

        {mock && !needsLmStudio && (
          <Notice
            title="Mock mode: replies are invented"
            text={
              config.auto_live
                ? "No model is running. As soon as LM Studio is installed, GLASSROOM switches to your real models by itself."
                : "No model is running. Switch to Live to use your models in LM Studio."
            }
          >
            <button type="button" className="pane-action-btn" onClick={() => void setProviderMode("live")}>
              Switch to Live
            </button>
          </Notice>
        )}
      </div>
    </div>
  );
};
