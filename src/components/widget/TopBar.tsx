import { Activity, Cpu, Mic, MonitorSpeaker, Settings } from "lucide-react";

import { IconButton } from "./IconButton";
import { StatusChip } from "./StatusChip";

import type { LiveSource } from "./dialogs/AudioDialog";

type Props = {
  modelLabel: string | null;
  vadActive: boolean;
  vadInstalled: boolean;
  liveSource: LiveSource;
  liveMode: boolean;

  onOpenModels: () => void;
  onOpenVad: () => void;
  onOpenAudio: () => void;
  onOpenSettings: () => void;

  // Pour faire ressortir visuellement quelle modale est ouverte.
  openDialog: "models" | "vad" | "audio" | "settings" | null;
};

function shortModel(name: string | null): string {
  if (!name) return "Aucun modèle";
  // Garde juste le filename sans path ni .bin
  const file = name.split(/[\\/]/).pop() ?? name;
  return file.replace(/\.bin$/i, "");
}

export function TopBar({
  modelLabel,
  vadActive,
  vadInstalled,
  liveSource,
  liveMode,
  onOpenModels,
  onOpenVad,
  onOpenAudio,
  onOpenSettings,
  openDialog,
}: Props) {
  const sourceLabel = liveMode
    ? liveSource === "system"
      ? "Système"
      : "Micro"
    : "Classique";
  const SourceIcon = liveMode && liveSource === "system" ? MonitorSpeaker : Mic;

  return (
    <header
      data-tauri-drag-region
      className="flex h-11 shrink-0 items-center justify-between gap-2 border-b bg-card/60 px-2.5"
    >
      <div className="flex min-w-0 flex-1 items-center gap-1.5">
        <StatusChip
          icon={Cpu}
          label={shortModel(modelLabel)}
          tone={modelLabel ? "active" : "warning"}
          title={modelLabel ?? "Aucun modèle Whisper actif"}
          onClick={onOpenModels}
        />
        <StatusChip
          icon={Activity}
          label={vadActive ? "VAD on" : vadInstalled ? "VAD off" : "VAD —"}
          tone={vadActive ? "active" : "neutral"}
          title="Voice Activity Detection (Silero)"
          onClick={onOpenVad}
        />
        <StatusChip
          icon={SourceIcon}
          label={sourceLabel}
          tone="neutral"
          title="Mode et source audio"
          onClick={onOpenAudio}
        />
      </div>
      <div className="flex shrink-0 items-center gap-0.5">
        <IconButton
          icon={Settings}
          label="Réglages"
          tone={openDialog === "settings" ? "active" : "default"}
          onClick={onOpenSettings}
        />
      </div>
    </header>
  );
}
