import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Check, Download, RefreshCw, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import { Button } from "@/components/ui/button";

type CatalogStatus = {
  name: string;
  display_name: string;
  size_mb: number;
  description: string;
  local_path: string | null;
  downloaded: boolean;
  is_active: boolean;
};

type DownloadProgress = {
  name: string;
  bytesDone: number;
  bytesTotal: number | null;
};

type Props = {
  /**
   * Notifie le parent qu'un modèle est devenu actif (téléchargé puis activé,
   * ou changement d'activation), pour qu'il puisse rafraîchir son `modelStatus`.
   */
  onModelActivated?: () => void;
  /**
   * Permet d'ouvrir le sélecteur de fichier manuel (modèle hors catalogue).
   */
  onPickCustom?: () => void;
};

function formatBytes(n: number): string {
  if (n < 1024) return `${n} o`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} Kio`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} Mio`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} Gio`;
}

export function ModelCatalog({ onModelActivated, onPickCustom }: Props) {
  const [catalog, setCatalog] = useState<CatalogStatus[]>([]);
  const [progress, setProgress] = useState<Record<string, DownloadProgress>>({});
  const [busy, setBusy] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const list = await invoke<CatalogStatus[]>("list_available_models");
      setCatalog(list);
    } catch (e) {
      console.warn("list_available_models failed:", e);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // Écoute l'event Tauri de progression (un seul listener pour tous les modèles).
  const setupRef = useRef<Promise<UnlistenFn> | null>(null);
  useEffect(() => {
    setupRef.current = listen<DownloadProgress>("model:download:progress", (event) => {
      // Le backend émet en snake_case (bytes_done, bytes_total) sérialisé
      // mais avec serde rename_all = camelCase il devient camelCase. On lit
      // les deux par tolérance.
      const raw = event.payload as DownloadProgress & {
        bytes_done?: number;
        bytes_total?: number | null;
      };
      const bytesDone = raw.bytesDone ?? raw.bytes_done ?? 0;
      const bytesTotal = raw.bytesTotal ?? raw.bytes_total ?? null;
      setProgress((prev) => ({
        ...prev,
        [raw.name]: { name: raw.name, bytesDone, bytesTotal },
      }));
    });
    return () => {
      void setupRef.current?.then((u) => u()).catch(() => {});
    };
  }, []);

  const handleDownload = async (name: string) => {
    setBusy(name);
    setProgress((p) => ({ ...p, [name]: { name, bytesDone: 0, bytesTotal: null } }));
    try {
      await invoke<string>("download_model", { name });
      toast.success("Modèle téléchargé et activé");
      await refresh();
      onModelActivated?.();
    } catch (e) {
      toast.error("Échec du téléchargement", { description: String(e) });
    } finally {
      setBusy(null);
      setProgress((p) => {
        const next = { ...p };
        delete next[name];
        return next;
      });
    }
  };

  const handleActivate = async (name: string) => {
    setBusy(name);
    try {
      await invoke<string>("activate_local_model", { name });
      toast.success("Modèle activé");
      await refresh();
      onModelActivated?.();
    } catch (e) {
      toast.error("Activation impossible", { description: String(e) });
    } finally {
      setBusy(null);
    }
  };

  const handleDelete = async (name: string) => {
    setBusy(name);
    try {
      await invoke("delete_local_model", { name });
      toast.message("Modèle supprimé");
      await refresh();
    } catch (e) {
      toast.error("Suppression impossible", { description: String(e) });
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <Button type="button" variant="outline" size="sm" onClick={() => void refresh()}>
          <RefreshCw className="size-3.5" data-icon="inline-start" />
          Actualiser
        </Button>
        {onPickCustom ? (
          <Button type="button" variant="ghost" size="sm" onClick={onPickCustom}>
            Modèle personnalisé…
          </Button>
        ) : null}
      </div>

      <div className="flex flex-col gap-2">
        {catalog.map((m) => {
          const prog = progress[m.name];
          const downloading = busy === m.name && prog;
          const ratio =
            prog && prog.bytesTotal
              ? Math.min(1, prog.bytesDone / prog.bytesTotal)
              : 0;
          const percent = Math.round(ratio * 100);
          return (
            <div
              key={m.name}
              className={`flex flex-col gap-1.5 rounded-md border p-3 ${
                m.is_active ? "border-primary/60 bg-primary/5" : "bg-card"
              }`}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-medium">{m.display_name}</span>
                  <span className="text-xs text-muted-foreground">~{m.size_mb} Mo</span>
                  {m.is_active ? (
                    <span className="inline-flex items-center gap-1 rounded-full bg-primary/10 px-2 py-0.5 text-[10px] font-medium text-primary">
                      <Check className="size-3" /> Actif
                    </span>
                  ) : m.downloaded ? (
                    <span className="rounded-full bg-muted px-2 py-0.5 text-[10px] text-muted-foreground">
                      Téléchargé
                    </span>
                  ) : null}
                </div>
                <div className="flex items-center gap-1">
                  {!m.downloaded ? (
                    <Button
                      type="button"
                      size="sm"
                      variant="default"
                      disabled={busy !== null}
                      onClick={() => void handleDownload(m.name)}
                    >
                      <Download className="size-3.5" data-icon="inline-start" />
                      Télécharger
                    </Button>
                  ) : !m.is_active ? (
                    <Button
                      type="button"
                      size="sm"
                      variant="default"
                      disabled={busy !== null}
                      onClick={() => void handleActivate(m.name)}
                    >
                      Activer
                    </Button>
                  ) : null}
                  {m.downloaded ? (
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      disabled={busy !== null || m.is_active}
                      title={m.is_active ? "Activez un autre modèle d'abord" : "Supprimer du disque"}
                      onClick={() => void handleDelete(m.name)}
                    >
                      <Trash2 className="size-3.5" />
                    </Button>
                  ) : null}
                </div>
              </div>
              <p className="text-xs text-muted-foreground">{m.description}</p>
              {downloading ? (
                <div className="flex items-center gap-2">
                  <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                    <div
                      className="h-full bg-primary transition-all"
                      style={{ width: prog?.bytesTotal ? `${percent}%` : "100%" }}
                    />
                  </div>
                  <span className="font-mono text-[10px] text-muted-foreground">
                    {prog?.bytesTotal
                      ? `${percent}% · ${formatBytes(prog.bytesDone)} / ${formatBytes(prog.bytesTotal)}`
                      : formatBytes(prog?.bytesDone ?? 0)}
                  </span>
                </div>
              ) : null}
            </div>
          );
        })}
      </div>
    </div>
  );
}
