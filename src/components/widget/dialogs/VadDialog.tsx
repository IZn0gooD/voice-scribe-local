import { VadCard } from "@/components/VadCard";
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
};

export function VadDialog({ open, onOpenChange }: Props) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Voice Activity Detection</DialogTitle>
          <DialogDescription>
            Silero v5 — réduit drastiquement les hallucinations et améliore les
            timestamps. Modèle léger (~2 Mo).
          </DialogDescription>
        </DialogHeader>
        <VadCard />
      </DialogContent>
    </Dialog>
  );
}
