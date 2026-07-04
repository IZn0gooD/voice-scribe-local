import type { LucideIcon } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

type Props = {
  icon: LucideIcon;
  label: string;
  onClick?: () => void;
  disabled?: boolean;
  variant?: "ghost" | "outline" | "default" | "destructive";
  size?: "icon-sm" | "icon" | "sm";
  tone?: "default" | "active";
};

/**
 * Bouton-icône avec tooltip. Utilisé dans la top-bar et la bottom-bar
 * pour densifier les actions sans sacrifier la découvrabilité.
 *
 * `tone="active"` met un anneau coloré pour indiquer un état (ex. dialog
 * ouvert, source sélectionnée).
 */
export function IconButton({
  icon: Icon,
  label,
  onClick,
  disabled,
  variant = "ghost",
  size = "icon-sm",
  tone = "default",
}: Props) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            type="button"
            variant={variant}
            size={size}
            disabled={disabled}
            onClick={onClick}
            aria-label={label}
            className={tone === "active" ? "ring-1 ring-primary/60" : undefined}
          >
            <Icon className="size-4" />
          </Button>
        }
      />
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}
