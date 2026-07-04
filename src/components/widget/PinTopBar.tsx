import { MoreVertical, PinOff, Square } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

function formatElapsed(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const m = Math.floor(s / 60);
  const sec = s % 60;
  return `${m.toString().padStart(2, "0")}:${sec.toString().padStart(2, "0")}`;
}

type Props = {
  recording: boolean;
  liveElapsed: number;
  onTogglePin: () => void;
  onMenu: () => void;
  onStop?: () => void;
};

/**
 * TopBar ultra-compacte affichée en mode Pin (always-on-top, fenêtre 360x380).
 * Hauteur 28px : juste le statut REC + chrono + menu kebab + unpin.
 * Le drag de la fenêtre se fait sur cette barre via `data-tauri-drag-region`.
 */
export function PinTopBar({ recording, liveElapsed, onTogglePin, onMenu, onStop }: Props) {
  return (
    <header
      data-tauri-drag-region
      className="flex h-7 shrink-0 select-none items-center justify-between gap-2 border-b bg-card/80 px-2 text-[11px]"
    >
      <div className="flex min-w-0 items-center gap-1.5">
        {recording ? (
          <button
            type="button"
            onClick={onStop}
            title="Arrêter"
            className="inline-flex items-center gap-1 rounded px-1 py-0.5 hover:bg-destructive/15"
          >
            <span className="inline-block size-1.5 animate-pulse rounded-full bg-red-500" />
            <span className="font-mono tabular-nums text-foreground">
              {formatElapsed(liveElapsed)}
            </span>
            <Square className="size-2.5 text-destructive" />
          </button>
        ) : (
          <span className="text-muted-foreground">Voice Scribe</span>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-0.5">
        <Tooltip>
          <TooltipTrigger
            render={
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                onClick={onMenu}
                aria-label="Menu"
              >
                <MoreVertical className="size-3" />
              </Button>
            }
          />
          <TooltipContent>Actions & réglages</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger
            render={
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                onClick={onTogglePin}
                aria-label="Désépingler"
              >
                <PinOff className="size-3" />
              </Button>
            }
          />
          <TooltipContent>Désépingler (mode standard)</TooltipContent>
        </Tooltip>
      </div>
    </header>
  );
}
