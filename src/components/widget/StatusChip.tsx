import type { LucideIcon } from "lucide-react";

import { cn } from "@/lib/utils";

type Tone = "neutral" | "active" | "warning";

const TONE_CLASS: Record<Tone, string> = {
  neutral: "border-border bg-muted/40 text-muted-foreground",
  active: "border-primary/40 bg-primary/10 text-primary",
  warning: "border-destructive/40 bg-destructive/10 text-destructive",
};

type Props = {
  icon?: LucideIcon;
  label: string;
  tone?: Tone;
  title?: string;
  onClick?: () => void;
};

/**
 * Petit chip d'état réutilisable pour la top-bar (modèle actif, VAD, source).
 * Reste lisible jusqu'à 320px de large.
 */
export function StatusChip({ icon: Icon, label, tone = "neutral", title, onClick }: Props) {
  const Tag = onClick ? "button" : "span";
  return (
    <Tag
      type={onClick ? "button" : undefined}
      onClick={onClick}
      title={title}
      className={cn(
        "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-medium leading-none",
        "transition-colors",
        onClick && "hover:bg-foreground/5 cursor-pointer",
        TONE_CLASS[tone],
      )}
    >
      {Icon ? <Icon className="size-3" /> : null}
      <span className="truncate max-w-[120px]">{label}</span>
    </Tag>
  );
}
