import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { ModelCatalog } from "@/components/ModelCatalog";

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onModelActivated?: () => void;
  onPickCustom?: () => void;
};

export function ModelDialog({ open, onOpenChange, onModelActivated, onPickCustom }: Props) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Modèles Whisper</DialogTitle>
          <DialogDescription>
            Téléchargez un modèle (Hugging Face) ou pointez vers un fichier{" "}
            <code className="text-xs">.bin</code> existant.
          </DialogDescription>
        </DialogHeader>
        <div className="max-h-[60vh] overflow-y-auto pr-1">
          <ModelCatalog
            onModelActivated={onModelActivated}
            onPickCustom={onPickCustom}
          />
        </div>
      </DialogContent>
    </Dialog>
  );
}
