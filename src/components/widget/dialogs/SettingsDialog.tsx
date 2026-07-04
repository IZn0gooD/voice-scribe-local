import { invoke } from "@tauri-apps/api/core";
import { RotateCcw, Trash2 } from "lucide-react";
import { toast } from "sonner";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  modelPath: string | null;
  onRestoreSession: () => Promise<void>;
};

export function SettingsDialog({ open, onOpenChange, modelPath, onRestoreSession }: Props) {
  const handleClearRecovery = async () => {
    try {
      await invoke("clear_recovery");
      toast.success("Sauvegarde de récupération effacée");
    } catch (e) {
      toast.error("Échec", { description: String(e) });
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Réglages</DialogTitle>
          <DialogDescription>
            Récupération de session, raccourcis et informations.
          </DialogDescription>
        </DialogHeader>

        <div className="flex flex-col gap-4">
          <section className="flex flex-col gap-2">
            <span className="text-xs font-medium uppercase tracking-wide text-muted-foreground">
              Récupération automatique
            </span>
            <p className="text-[11px] text-muted-foreground">
              Le transcript courant est sauvegardé toutes les 30 secondes. Si
              l'app crashe, la dernière session est proposée au démarrage
              suivant pendant 24 h.
            </p>
            <div className="flex flex-wrap gap-2">
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => {
                  void onRestoreSession();
                  onOpenChange(false);
                }}
              >
                <RotateCcw className="size-3.5" data-icon="inline-start" />
                Restaurer la dernière session
              </Button>
              <Button
                type="button"
                size="sm"
                variant="ghost"
                onClick={() => void handleClearRecovery()}
              >
                <Trash2 className="size-3.5" data-icon="inline-start" />
                Effacer
              </Button>
            </div>
          </section>

          <section className="flex flex-col gap-2">
            <span className="text-xs font-medium uppercase tracking-wide text-muted-foreground">
              Raccourci global
            </span>
            <p className="text-[11px] text-muted-foreground">
              <kbd className="rounded border bg-muted px-1.5 py-0.5 font-mono text-[10px]">
                Ctrl + Shift + L
              </kbd>{" "}
              démarre / arrête le live depuis n'importe quelle application.
            </p>
          </section>

          <section className="flex flex-col gap-2">
            <span className="text-xs font-medium uppercase tracking-wide text-muted-foreground">
              Modèle actif
            </span>
            <code className="break-all rounded bg-muted/40 px-2 py-1 text-[11px]">
              {modelPath ?? "Aucun"}
            </code>
          </section>
        </div>
      </DialogContent>
    </Dialog>
  );
}
