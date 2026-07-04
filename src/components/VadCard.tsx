import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Activity, Check, Download, Power } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import { Button } from "@/components/ui/button";

type VadStatus = {
  downloaded: boolean;
  local_path: string | null;
  enabled: boolean;
  threshold: number;
  size_mb: number;
};

type DownloadProgress = {
  name: string;
  bytesDone: number;
  bytesTotal: number | null;
};

function formatBytes(n: number): string {
  if (n < 1024) return `${n} o`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} Kio`;
  return `${(n / (1024 * 1024)).toFixed(1)} Mio`;
}

export function VadCard() {
  const [status, setStatus] = useState<VadStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<DownloadProgress | null>(null);

  const refresh = useCallback(async () => {
    try {
      const s = await invoke<VadStatus>("vad_status");
      setStatus(s);
    } catch (e) {
      console.warn("vad_status failed:", e);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // Listener progression : monté une seule fois (StrictMode-safe).
  const setupRef = useRef<Promise<UnlistenFn> | null>(null);
  useEffect(() => {
    setupRef.current = listen<DownloadProgress>("vad:download:progress", (event) => {
      const raw = event.payload as DownloadProgress & {
        bytes_done?: number;
        bytes_total?: number | null;
      };
      const bytesDone = raw.bytesDone ?? raw.bytes_done ?? 0;
      const bytesTotal = raw.bytesTotal ?? raw.bytes_total ?? null;
      setProgress({ name: raw.name, bytesDone, bytesTotal });
    });
    return () => {
      void setupRef.current?.then((u) => u()).catch(() => {});
    };
  }, []);

  const handleDownload = async () => {
    setBusy(true);
    setProgress({ name: "silero", bytesDone: 0, bytesTotal: null });
    try {
      await invoke<string>("download_vad_model");
      toast.success("Silero VAD installé");
      await refresh();
    } catch (e) {
      toast.error("Échec du téléchargement Silero", { description: String(e) });
    } finally {
      setBusy(false);
      setProgress(null);
    }
  };

  const handleToggle = async () => {
    if (!status) return;
    setBusy(true);
    try {
      const next = !status.enabled;
      await invoke("set_vad_enabled", { enabled: next });
      setStatus({ ...status, enabled: next });
      toast.message(
        next
          ? "VAD activée — prend effet à la prochaine session"
          : "VAD désactivée — prend effet à la prochaine session",
      );
    } catch (e) {
      toast.error("Modif. impossible", { description: String(e) });
    } finally {
      setBusy(false);
    }
  };

  // Slider : on ne pousse au backend qu'au release pour éviter l'I/O par tick.
  const handleThresholdCommit = async (value: number) => {
    if (!status) return;
    try {
      await invoke("set_vad_threshold", { threshold: value });
      setStatus({ ...status, threshold: value });
    } catch (e) {
      toast.error("Seuil non sauvegardé", { description: String(e) });
    }
  };

  if (!status) {
    return (
      <div className="rounded-md border bg-card p-3 text-xs text-muted-foreground">
        Chargement de l'état VAD…
      </div>
    );
  }

  const ratio =
    progress && progress.bytesTotal
      ? Math.min(1, progress.bytesDone / progress.bytesTotal)
      : 0;
  const percent = Math.round(ratio * 100);

  return (
    <div
      className={`flex flex-col gap-2 rounded-md border p-3 ${
        status.downloaded && status.enabled ? "border-primary/60 bg-primary/5" : "bg-card"
      }`}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Activity className="size-4 text-primary" />
          <span className="text-sm font-medium">Silero VAD</span>
          <span className="text-xs text-muted-foreground">~{status.size_mb} Mo</span>
          {status.downloaded ? (
            status.enabled ? (
              <span className="inline-flex items-center gap-1 rounded-full bg-primary/10 px-2 py-0.5 text-[10px] font-medium text-primary">
                <Check className="size-3" /> Active
              </span>
            ) : (
              <span className="rounded-full bg-muted px-2 py-0.5 text-[10px] text-muted-foreground">
                Installée, désactivée
              </span>
            )
          ) : (
            <span className="rounded-full bg-muted px-2 py-0.5 text-[10px] text-muted-foreground">
              Non installée
            </span>
          )}
        </div>
        <div className="flex items-center gap-1">
          {!status.downloaded ? (
            <Button
              type="button"
              size="sm"
              variant="default"
              disabled={busy}
              onClick={() => void handleDownload()}
            >
              <Download className="size-3.5" data-icon="inline-start" />
              Télécharger
            </Button>
          ) : (
            <Button
              type="button"
              size="sm"
              variant={status.enabled ? "ghost" : "default"}
              disabled={busy}
              onClick={() => void handleToggle()}
            >
              <Power className="size-3.5" data-icon="inline-start" />
              {status.enabled ? "Désactiver" : "Activer"}
            </Button>
          )}
        </div>
      </div>

      <p className="text-xs text-muted-foreground">
        Voice Activity Detection neuronale (Silero v5). Whisper ne décode plus
        que les segments parlés : zéro hallucination sur silence/musique,
        timestamps plus précis, CPU économisé.
      </p>

      {progress ? (
        <div className="flex items-center gap-2">
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
            <div
              className="h-full bg-primary transition-all"
              style={{ width: progress.bytesTotal ? `${percent}%` : "100%" }}
            />
          </div>
          <span className="font-mono text-[10px] text-muted-foreground">
            {progress.bytesTotal
              ? `${percent}% · ${formatBytes(progress.bytesDone)} / ${formatBytes(progress.bytesTotal)}`
              : formatBytes(progress.bytesDone)}
          </span>
        </div>
      ) : null}

      {status.downloaded && status.enabled ? (
        <div className="flex items-center gap-3 pt-1">
          <span className="text-[11px] uppercase tracking-wide text-muted-foreground">
            Seuil
          </span>
          <input
            type="range"
            min={0.2}
            max={0.8}
            step={0.05}
            defaultValue={status.threshold}
            onChange={(e) =>
              setStatus({ ...status, threshold: Number(e.target.value) })
            }
            onPointerUp={(e) =>
              void handleThresholdCommit(Number((e.target as HTMLInputElement).value))
            }
            onKeyUp={(e) =>
              void handleThresholdCommit(Number((e.target as HTMLInputElement).value))
            }
            className="h-1.5 flex-1 cursor-pointer accent-primary"
          />
          <span className="w-10 text-right font-mono text-xs tabular-nums text-muted-foreground">
            {status.threshold.toFixed(2)}
          </span>
        </div>
      ) : null}
      {status.downloaded && status.enabled ? (
        <p className="text-[11px] text-muted-foreground">
          Plus haut = plus strict (filtre voix faibles, élimine bruits). Défaut
          conseillé : 0,50.
        </p>
      ) : null}
    </div>
  );
}
