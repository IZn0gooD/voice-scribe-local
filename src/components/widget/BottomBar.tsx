import { Copy, FileDown, Mic, Pin, PinOff, Radio, Square } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

import { IconButton } from "./IconButton";

function formatElapsed(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const pad = (n: number) => n.toString().padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(sec)}` : `${pad(m)}:${pad(sec)}`;
}

type Props = {
  liveMode: boolean;
  recording: boolean; // batch
  liveRecording: boolean;
  liveStopping: boolean;
  transcribing: boolean;

  modelOk: boolean;
  hasTranscript: boolean;
  hasSegments: boolean;

  liveElapsed: number;
  committedSegments: number;

  onStartBatch: () => void;
  onStopBatch: () => void;
  onStartLive: () => void;
  onStopLive: () => void;

  onCopy: () => void;
  onSaveTxt: () => void;
  onExportSrt: () => void;
  onExportVtt: () => void;

  pinned: boolean;
  onTogglePin: () => void;
};

export function BottomBar({
  liveMode,
  recording,
  liveRecording,
  liveStopping,
  transcribing,
  modelOk,
  hasTranscript,
  hasSegments,
  liveElapsed,
  committedSegments,
  onStartBatch,
  onStopBatch,
  onStartLive,
  onStopLive,
  onCopy,
  onSaveTxt,
  onExportSrt,
  onExportVtt,
  pinned,
  onTogglePin,
}: Props) {
  const isRecording = liveMode ? liveRecording : recording;
  const isBusy = liveMode ? liveStopping : transcribing;
  const startDisabled = !modelOk || isBusy;

  const recButton = liveMode ? (
    !liveRecording ? (
      <Button
        type="button"
        size="sm"
        disabled={startDisabled}
        onClick={onStartLive}
        className="font-medium"
      >
        <Radio className="size-3.5" data-icon="inline-start" />
        Démarrer
      </Button>
    ) : (
      <Button
        type="button"
        size="sm"
        variant="destructive"
        disabled={liveStopping}
        onClick={onStopLive}
        className="font-medium"
      >
        <Square className="size-3.5" data-icon="inline-start" />
        Arrêter
      </Button>
    )
  ) : !recording ? (
    <Button
      type="button"
      size="sm"
      disabled={startDisabled}
      onClick={onStartBatch}
      className="font-medium"
    >
      <Mic className="size-3.5" data-icon="inline-start" />
      Enregistrer
    </Button>
  ) : (
    <Button
      type="button"
      size="sm"
      variant="destructive"
      onClick={onStopBatch}
      className="font-medium"
    >
      <Square className="size-3.5" data-icon="inline-start" />
      Arrêter
    </Button>
  );

  return (
    <footer className="flex h-12 shrink-0 items-center justify-between gap-2 border-t bg-card/60 px-2.5">
      <div className="flex min-w-0 items-center gap-2">
        {recButton}
        {isRecording ? (
          <span className="inline-flex shrink-0 items-center gap-1 text-[11px] tabular-nums text-muted-foreground">
            <span className="inline-block size-1.5 animate-pulse rounded-full bg-red-500" />
            {formatElapsed(liveElapsed)}
            {liveMode && committedSegments > 0 ? (
              <span className="ml-1 text-muted-foreground/70">
                · {committedSegments}
              </span>
            ) : null}
          </span>
        ) : null}
      </div>

      <div className="flex shrink-0 items-center gap-0.5">
        <IconButton
          icon={Copy}
          label="Copier"
          onClick={onCopy}
          disabled={!hasTranscript}
        />
        <IconButton
          icon={FileDown}
          label="Enregistrer .txt"
          onClick={onSaveTxt}
          disabled={!hasTranscript}
        />
        <Tooltip>
          <TooltipTrigger
            render={
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                disabled={!hasSegments}
                onClick={onExportSrt}
                aria-label="Exporter .srt"
              >
                <span className="text-[10px] font-semibold">SRT</span>
              </Button>
            }
          />
          <TooltipContent>Exporter .srt (sous-titres)</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger
            render={
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                disabled={!hasSegments}
                onClick={onExportVtt}
                aria-label="Exporter .vtt"
              >
                <span className="text-[10px] font-semibold">VTT</span>
              </Button>
            }
          />
          <TooltipContent>Exporter .vtt (sous-titres web)</TooltipContent>
        </Tooltip>
        <div className="mx-1 h-4 w-px bg-border" />
        <IconButton
          icon={pinned ? PinOff : Pin}
          label={pinned ? "Désépingler (mode standard)" : "Épingler par-dessus tout"}
          onClick={onTogglePin}
          tone={pinned ? "active" : "default"}
        />
      </div>
    </footer>
  );
}
