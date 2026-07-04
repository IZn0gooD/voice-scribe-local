import { Mic, MonitorSpeaker, Radio } from "lucide-react";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

export type LiveSource = "mic" | "system";

type AudioOutputDevice = {
  id: string;
  name: string;
  isDefault: boolean;
};

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;

  liveMode: boolean;
  onLiveModeChange: (live: boolean) => void;

  liveSource: LiveSource;
  onLiveSourceChange: (s: LiveSource) => void;

  systemAvailable: boolean;
  systemOutputs: AudioOutputDevice[];
  selectedOutputId: string;
  onSelectedOutputIdChange: (id: string) => void;

  /** Désactive les contrôles pendant un enregistrement actif. */
  locked: boolean;
};

export function AudioDialog({
  open,
  onOpenChange,
  liveMode,
  onLiveModeChange,
  liveSource,
  onLiveSourceChange,
  systemAvailable,
  systemOutputs,
  selectedOutputId,
  onSelectedOutputIdChange,
  locked,
}: Props) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Audio & mode</DialogTitle>
          <DialogDescription>
            Choisissez le mode de transcription et la source audio. Verrouillé
            pendant un enregistrement.
          </DialogDescription>
        </DialogHeader>

        <div className="flex flex-col gap-4">
          <section className="flex flex-col gap-2">
            <span className="text-xs font-medium uppercase tracking-wide text-muted-foreground">
              Mode
            </span>
            <div className="flex flex-wrap gap-2">
              <Button
                type="button"
                variant={!liveMode ? "default" : "outline"}
                size="sm"
                disabled={locked}
                onClick={() => onLiveModeChange(false)}
              >
                Classique
              </Button>
              <Button
                type="button"
                variant={liveMode ? "default" : "outline"}
                size="sm"
                disabled={locked}
                onClick={() => onLiveModeChange(true)}
              >
                <Radio className="size-3.5" data-icon="inline-start" />
                Temps réel
              </Button>
            </div>
            <p className="text-[11px] text-muted-foreground">
              <strong>Classique</strong> : transcription après arrêt.{" "}
              <strong>Temps réel</strong> : commits progressifs ~28 s, brouillon
              affiché en continu.
            </p>
          </section>

          {liveMode ? (
            <section className="flex flex-col gap-2">
              <span className="text-xs font-medium uppercase tracking-wide text-muted-foreground">
                Source
              </span>
              <div className="flex flex-wrap gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant={liveSource === "mic" ? "default" : "outline"}
                  disabled={locked}
                  onClick={() => onLiveSourceChange("mic")}
                >
                  <Mic className="size-3.5" data-icon="inline-start" />
                  Micro
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant={liveSource === "system" ? "default" : "outline"}
                  disabled={!systemAvailable || locked}
                  onClick={() => onLiveSourceChange("system")}
                  title={
                    systemAvailable
                      ? "Capture du son de sortie système"
                      : "Indisponible sur cet OS / build"
                  }
                >
                  <MonitorSpeaker className="size-3.5" data-icon="inline-start" />
                  Son système
                </Button>
              </div>
              {liveSource === "system" && systemOutputs.length > 0 ? (
                <label className="flex flex-col gap-1 text-xs">
                  <span className="text-muted-foreground">
                    Périphérique de sortie
                  </span>
                  <select
                    className="rounded-md border bg-background px-2 py-1 text-sm"
                    value={selectedOutputId}
                    disabled={locked}
                    onChange={(e) => onSelectedOutputIdChange(e.target.value)}
                  >
                    {systemOutputs.map((d) => (
                      <option key={d.id} value={d.id}>
                        {d.name}
                        {d.isDefault ? " (défaut)" : ""}
                      </option>
                    ))}
                  </select>
                </label>
              ) : null}
              {liveSource === "system" && !systemAvailable ? (
                <p className="text-xs text-destructive">
                  Capture système indisponible sur ce build. Bascule sur le
                  micro.
                </p>
              ) : null}
            </section>
          ) : null}

          <section className="rounded-md border bg-muted/30 p-2.5 text-[11px] text-muted-foreground">
            Raccourci global :{" "}
            <kbd className="rounded border bg-background px-1.5 py-0.5 font-mono text-[10px]">
              Ctrl + Shift + L
            </kbd>{" "}
            démarre/arrête le live, même hors application.
          </section>
        </div>
      </DialogContent>
    </Dialog>
  );
}
