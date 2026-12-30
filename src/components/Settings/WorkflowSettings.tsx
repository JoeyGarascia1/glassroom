import React, { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../../api";
import { useCockpitStore } from "../../store/useCockpitStore";
import type { HardwareProfile, ShortcutErrors } from "../../types";
import { CopyButton } from "../CopyButton";
import { AgentFolders } from "./AgentFolders";
import { DownloadField, NumberField, ShortcutField, Toggle } from "./fields";

/** Settings for running Glassroom beside a frontier chat and a work app. */
export const WorkflowSettings: React.FC = () => {
  const { config, voice, downloads, mcpEndpoint, mcpError } = useCockpitStore(
    useShallow((s) => ({
      config: s.config,
      voice: s.voice,
      downloads: s.downloads,
      mcpEndpoint: s.mcpEndpoint,
      mcpError: s.mcpError,
    }))
  );
  const updateConfig = useCockpitStore((s) => s.updateConfig);
  const setActiveTab = useCockpitStore((s) => s.setActiveTab);
  const setKeysOpen = useCockpitStore((s) => s.setKeysOpen);
  const downloadSttModel = useCockpitStore((s) => s.downloadSttModel);
  const downloadTtsModel = useCockpitStore((s) => s.downloadTtsModel);

  const [shortcutErrors, setShortcutErrors] = useState<ShortcutErrors | null>(null);
  useEffect(() => {
    void api.shortcutErrors().then(setShortcutErrors);
  }, []);

  const profile = config?.profiles[config.active_profile];
  if (!config || !profile) return null;

  const saveShortcut = async (patch: { voice_shortcut: string } | { summon_shortcut: string }) => {
    const saved = await updateConfig(patch);
    if (saved) setShortcutErrors(await api.shortcutErrors());
    return saved;
  };

  const profileKey = config.active_profile;
  const saveProfile = (patch: Partial<HardwareProfile>) =>
    updateConfig((now) => ({
      profiles: { ...now.profiles, [profileKey]: { ...now.profiles[profileKey], ...patch } },
    }));

  return (
    <>
      <div className="stage-glass-card">
        <div className="stage-card-title">Beside Other Apps</div>
        <Toggle
          label="Float on top"
          hint="Keeps this window above your frontier chat and work app."
          on={config.always_on_top}
          onChange={(always_on_top) => void updateConfig({ always_on_top })}
        />
        <ShortcutField
          label="Show or hide GLASSROOM, from any app"
          hint="Opens it with the cursor in the message box; again, and it is gone. Leave empty to turn it off."
          placeholder="Control+Alt+G"
          error={shortcutErrors?.summon}
          value={config.summon_shortcut}
          onSave={(summon_shortcut) => saveShortcut({ summon_shortcut })}
        />
        <Toggle
          label="Menu bar icon"
          hint="Shows how many jobs run, and a dot when something needs you."
          on={config.menu_bar_icon}
          onChange={(menu_bar_icon) => void updateConfig({ menu_bar_icon })}
        />
        <div className="setting-actions">
          <button type="button" className="kbd-chip" onClick={() => setKeysOpen(true)}>
            Show all keys (⌘/)
          </button>
        </div>
      </div>

      <div className="stage-glass-card">
        <div className="stage-card-title">Connect an Agent</div>
        <div className="mcp-status-line">
          <span className={`health-dot ${mcpEndpoint ? "healthy" : "offline"}`} />
          <span>{mcpEndpoint ? "Running" : (mcpError ?? "Not running")}</span>
        </div>
        {mcpEndpoint && <code className="mcp-endpoint">{mcpEndpoint}</code>}
        <div className="setting-actions">
          {mcpEndpoint && <CopyButton text={mcpEndpoint} label="Copy endpoint" />}
          <button type="button" className="kbd-chip" onClick={() => setActiveTab("mcp")}>
            Set up a client
          </button>
        </div>
      </div>

      <AgentFolders />

      <div className="stage-glass-card">
        <div className="stage-card-title">Voice</div>
        <Toggle
          label="Announce delegated tasks aloud"
          hint="Says which tasks have ended, at most once a minute. Off, only the menu bar tells you."
          on={config.voice_announce_orchestrator}
          onChange={(voice_announce_orchestrator) =>
            void updateConfig({ voice_announce_orchestrator })
          }
        />
        <ShortcutField
          label="Talk shortcut, from any app"
          hint="Press once to talk, again to send. Leave empty to turn it off."
          placeholder="Control+Alt+Space"
          error={shortcutErrors?.voice}
          value={config.voice_shortcut}
          onSave={(voice_shortcut) => saveShortcut({ voice_shortcut })}
        />
        <DownloadField
          label="Speech-to-text model"
          hint={`${profile.voice_stt_model}, needed to talk to GLASSROOM.`}
          installed={voice.stt_model_present}
          state={downloads[profile.voice_stt_model]}
          onDownload={() => void downloadSttModel()}
        />
        <DownloadField
          label="Speech voice"
          hint="Kokoro, 354 MB from GitHub. Without it nothing is read aloud."
          installed={voice.tts_model_present}
          state={downloads["kokoro-voice"]}
          onDownload={() => void downloadTtsModel()}
        />
      </div>

      <div className="stage-glass-card">
        <div className="stage-card-title">This Mac</div>
        <NumberField
          label="Memory for models"
          hint={
            config.detected_host_gb
              ? `This Mac has ${Math.round(config.detected_host_gb)} GB.`
              : undefined
          }
          unit="GB"
          value={profile.metal_budget_gb}
          min={1}
          max={1024}
          step={0.5}
          onCommit={(metal_budget_gb) => saveProfile({ metal_budget_gb })}
        />
        <NumberField
          label="How much a chat can hold"
          hint="Its files, questions and answers together, also called context. More takes more memory. A model that is loaded keeps its size until it is loaded again."
          unit="tokens"
          value={profile.default_context_length}
          min={1024}
          max={1048576}
          step={1024}
          onCommit={(default_context_length) => saveProfile({ default_context_length })}
        />
        <NumberField
          label="Models loaded at once"
          value={profile.max_concurrent_models}
          min={1}
          max={8}
          onCommit={(max_concurrent_models) => saveProfile({ max_concurrent_models })}
        />
        <NumberField
          label="Chats running at once"
          hint="With two or more, one stays free for you. Other agent tasks wait in line. Models need more free memory the higher this is."
          value={profile.max_concurrent_streams}
          min={1}
          max={16}
          onCommit={(max_concurrent_streams) => saveProfile({ max_concurrent_streams })}
        />
        <Toggle
          label="Unload idle models to make room"
          on={profile.auto_unload_on_switch}
          onChange={(auto_unload_on_switch) => void saveProfile({ auto_unload_on_switch })}
        />
      </div>
    </>
  );
};
