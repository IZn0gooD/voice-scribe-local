import { LogicalSize, getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";

export type WindowMode = "standard" | "pin";

const STORAGE_KEY = "vsl:window-mode";

const SIZES: Record<WindowMode, { width: number; height: number }> = {
  standard: { width: 420, height: 560 },
  pin: { width: 360, height: 380 },
};

function loadInitial(): WindowMode {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw === "pin" || raw === "standard") return raw;
  } catch {
    // SSR / privacy mode : pas grave, on retombe sur la valeur par défaut.
  }
  return "standard";
}

/**
 * Pilote le mode fenêtre (compact standard vs widget flottant always-on-top).
 *
 * - Persiste la sélection dans `localStorage`.
 * - Au montage, ré-applique le mode mémorisé à la fenêtre Tauri (taille + AOT).
 * - Expose `togglePin` pour basculer à la volée.
 *
 * Toutes les opérations Tauri sont fail-silent : si la commande native échoue
 * (permission, build web standalone, etc.), on conserve le state UI sans
 * casser le rendu.
 */
export function useWindowMode() {
  const [mode, setMode] = useState<WindowMode>(loadInitial);
  // Évite la double-application au mount (StrictMode dev).
  const appliedRef = useRef<WindowMode | null>(null);

  const apply = useCallback(async (next: WindowMode) => {
    try {
      const win = getCurrentWindow();
      const { width, height } = SIZES[next];
      await win.setAlwaysOnTop(next === "pin");
      await win.setSize(new LogicalSize(width, height));
    } catch (e) {
      console.warn("useWindowMode.apply failed:", e);
    }
  }, []);

  useEffect(() => {
    if (appliedRef.current === mode) return;
    appliedRef.current = mode;
    void apply(mode);
    try {
      localStorage.setItem(STORAGE_KEY, mode);
    } catch {
      /* idem loadInitial */
    }
  }, [mode, apply]);

  const togglePin = useCallback(() => {
    setMode((m) => (m === "pin" ? "standard" : "pin"));
  }, []);

  return { mode, togglePin, isPinned: mode === "pin" } as const;
}
