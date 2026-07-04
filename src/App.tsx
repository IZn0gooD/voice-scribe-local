import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  isRegistered as shortcutIsRegistered,
  register as registerShortcut,
  unregister as unregisterShortcut,
} from "@tauri-apps/plugin-global-shortcut";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

const LIVE_TOGGLE_SHORTCUT = "CommandOrControl+Shift+L";

import { Textarea } from "@/components/ui/textarea";
import { TooltipProvider } from "@/components/ui/tooltip";
import { BottomBar } from "@/components/widget/BottomBar";
import { PinTopBar } from "@/components/widget/PinTopBar";
import { TopBar } from "@/components/widget/TopBar";
import { AudioDialog } from "@/components/widget/dialogs/AudioDialog";
import { ModelDialog } from "@/components/widget/dialogs/ModelDialog";
import { SettingsDialog } from "@/components/widget/dialogs/SettingsDialog";
import { VadDialog } from "@/components/widget/dialogs/VadDialog";
import { useWindowMode } from "@/hooks/useWindowMode";
import {
  startLiveCapture,
  startRecording,
  type LiveCaptureHandle,
  type RecordingSession,
} from "@/lib/audioCapture";
import { segmentsToSrt, segmentsToVtt } from "@/lib/subtitles";
import { mergeWithStablePrefix, sanitizeTranscriptText } from "@/lib/transcriptUtils";

type ModelStatus = {
  configured_path: string | null;
  file_exists: boolean;
  resolved_path: string | null;
};

type RecoverySnapshot = {
  text: string;
  saved_at_ms: number;
  live_was_active: boolean;
};

const AUTOSAVE_INTERVAL_MS = 30_000;

type LivePartialPayload = {
  text: string;
  tick: number;
  words: string[];
};

type TranscriptSegment = {
  start_ms: number;
  end_ms: number;
  text: string;
};

type LiveDonePayload = {
  finalText: string;
  segments: TranscriptSegment[];
};

type LiveCommittedPayload = {
  text: string;
  index: number;
  seconds: number;
  segments: TranscriptSegment[];
};

type TranscriptionResult = {
  text: string;
  segments: TranscriptSegment[];
};

type LiveErrorPayload = {
  message: string;
};

type AudioOutputDevice = {
  id: string;
  name: string;
  isDefault: boolean;
};

type LiveSource = "mic" | "system";

const LIVE_PUSH_INTERVAL_MS = 200;
const PARTIAL_DEBOUNCE_MS = 80;
const WORD_REVEAL_MS = 65;

export default function App() {
  const [modelStatus, setModelStatus] = useState<ModelStatus | null>(null);
  const [transcript, setTranscript] = useState("");
  const [recording, setRecording] = useState(false);
  const [transcribing, setTranscribing] = useState(false);
  const [session, setSession] = useState<RecordingSession | null>(null);

  const [liveMode, setLiveMode] = useState(false);
  const [liveRecording, setLiveRecording] = useState(false);
  const [liveStopping, setLiveStopping] = useState(false);
  const [liveDraftSmoothed, setLiveDraftSmoothed] = useState("");
  const [liveWords, setLiveWords] = useState<string[]>([]);
  const [liveTick, setLiveTick] = useState(0);
  const [revealedWordCount, setRevealedWordCount] = useState(0);

  const [liveSource, setLiveSource] = useState<LiveSource>("mic");
  const [systemOutputs, setSystemOutputs] = useState<AudioOutputDevice[]>([]);
  const [selectedOutputId, setSelectedOutputId] = useState<string>("");
  const [systemAvailable, setSystemAvailable] = useState(true);
  const [liveStartedAt, setLiveStartedAt] = useState<number | null>(null);
  const [liveElapsed, setLiveElapsed] = useState(0);
  const [committedSegments, setCommittedSegments] = useState(0);

  // Segments cumulés (timestamps absolus session) pour l'export SRT/VTT.
  // Désynchronisé du transcript éditable si l'utilisateur modifie le texte
  // à la main — c'est un compromis assumé : l'export reflète la transcription
  // brute par Whisper, l'utilisateur garde la version éditée pour le copier.
  const [transcriptSegments, setTranscriptSegments] = useState<TranscriptSegment[]>([]);

  // UI widget : quel dialog est ouvert (un seul à la fois) + mode fenêtre
  // (compact standard ↔ widget flottant always-on-top).
  type OpenDialog = "models" | "vad" | "audio" | "settings" | null;
  const [openDialog, setOpenDialog] = useState<OpenDialog>(null);
  const [vadActive, setVadActive] = useState(false);
  const [vadInstalled, setVadInstalled] = useState(false);
  const { mode: windowMode, isPinned, togglePin } = useWindowMode();

  const refreshVadStatus = useCallback(async () => {
    try {
      const s = await invoke<{
        downloaded: boolean;
        enabled: boolean;
      }>("vad_status");
      setVadInstalled(s.downloaded);
      setVadActive(s.downloaded && s.enabled);
    } catch {
      // Silencieux : l'absence de la commande ne doit pas casser l'UI.
    }
  }, []);

  useEffect(() => {
    void refreshVadStatus();
  }, [refreshVadStatus]);

  const liveCaptureRef = useRef<LiveCaptureHandle | null>(null);
  const pcmAccRef = useRef<Float32Array[]>([]);
  const pushIntervalRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const partialDebounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const refreshModel = useCallback(async () => {
    try {
      const s = await invoke<ModelStatus>("get_model_status");
      setModelStatus(s);
    } catch (e) {
      console.error(e);
    }
  }, []);

  useEffect(() => {
    void refreshModel();
  }, [refreshModel]);

  // -------- Auto-save & recovery --------
  // Charge la dernière session sauvegardée (écrasée à chaque autosave). Si
  // elle est récente, propose un toast actionnable. Réutilisable depuis le
  // SettingsDialog (« Restaurer manuellement »).
  const loadRecoveryAndPrompt = useCallback(async (silentIfMissing: boolean) => {
    try {
      const snap = await invoke<RecoverySnapshot | null>("load_recovery");
      if (!snap) {
        if (!silentIfMissing) {
          toast.message("Aucune session sauvegardée");
        }
        return;
      }
      const ageMs = Date.now() - snap.saved_at_ms;
      const FRESH_WINDOW_MS = 24 * 60 * 60 * 1000;
      if (ageMs > FRESH_WINDOW_MS) {
        if (silentIfMissing) {
          // Auto-cleanup au démarrage si trop vieux.
          void invoke("clear_recovery").catch(() => {});
          return;
        }
        // Sinon on propose quand même : l'utilisateur a explicitement demandé.
      }
      const previewLen = snap.text.length;
      const ageMin = Math.max(1, Math.round(ageMs / 60_000));
      toast.message("Session précédente détectée", {
        description: `Sauvegarde d'il y a ${ageMin} min · ${previewLen} caractères${
          snap.live_was_active ? " (live actif)" : ""
        }.`,
        duration: 15_000,
        action: {
          label: "Restaurer",
          onClick: () => {
            setTranscript((prev) =>
              prev.trim() ? `${prev.trimEnd()}\n\n${snap.text}` : snap.text,
            );
            toast.success("Session restaurée");
          },
        },
        cancel: {
          label: "Ignorer",
          onClick: () => {
            void invoke("clear_recovery").catch(() => {});
          },
        },
      });
    } catch (e) {
      console.warn("Recovery load failed:", e);
      if (!silentIfMissing) {
        toast.error("Impossible de charger la sauvegarde", {
          description: String(e),
        });
      }
    }
  }, []);

  useEffect(() => {
    void loadRecoveryAndPrompt(true);
  }, [loadRecoveryAndPrompt]);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const list = await invoke<AudioOutputDevice[]>("list_audio_outputs");
        if (cancelled) return;
        setSystemOutputs(list);
        setSystemAvailable(true);
        const def = list.find((d) => d.isDefault) ?? list[0];
        if (def && !selectedOutputId) {
          setSelectedOutputId(def.id);
        }
      } catch (e) {
        if (cancelled) return;
        setSystemAvailable(false);
        console.warn("Capture système indisponible :", e);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [selectedOutputId]);

  useEffect(() => {
    // ATTENTION : sous React StrictMode (dev), useEffect est monté/démonté/remonté
    // en pipeline. Le pattern naïf `if (!cancelled) unsubs.push(u)` laisse fuiter
    // les listeners enregistrés par le premier mount (ils ne sont jamais désabonnés),
    // ce qui produit des events DUPLIQUÉS (chaque commit / partial reçu 2 fois).
    //
    // Solution robuste : on retourne la liste des unsubs depuis la promesse de
    // setup, et le cleanup attend cette résolution avant de tout désabonner —
    // y compris pour le mount qui a déjà été marqué démonté par StrictMode.
    const setupPromise: Promise<UnlistenFn[]> = (async () => {
      const u1 = await listen<LivePartialPayload>("live:partial", (event) => {
        if (partialDebounceRef.current) {
          clearTimeout(partialDebounceRef.current);
        }
        partialDebounceRef.current = setTimeout(() => {
          const { text, tick, words } = event.payload;
          const clean = sanitizeTranscriptText(text);
          setLiveDraftSmoothed((prev) => mergeWithStablePrefix(prev, clean));
          setLiveTick(tick);
          setLiveWords(words.map((w) => sanitizeTranscriptText(w)));
          setRevealedWordCount(0);
        }, PARTIAL_DEBOUNCE_MS);
      });

      const u2 = await listen<LiveDonePayload>("live:done", (event) => {
        const raw = event.payload.finalText ?? (event.payload as { final_text?: string }).final_text;
        const finalText = sanitizeTranscriptText(raw ?? "");
        const segs = event.payload.segments ?? [];
        setLiveDraftSmoothed("");
        setLiveWords([]);
        setRevealedWordCount(0);
        if (finalText) {
          setTranscript((t) => {
            if (!t) {
              return finalText;
            }
            return `${t.trimEnd()} ${finalText}`;
          });
        }
        if (segs.length > 0) {
          setTranscriptSegments((cur) => [...cur, ...segs]);
        }
      });

      const u3 = await listen<LiveErrorPayload>("live:error", (event) => {
        const msg = event.payload.message;
        toast.error("Transcription live", { description: msg });
      });

      const u4 = await listen<LiveCommittedPayload>("live:committed", (event) => {
        const txt = sanitizeTranscriptText(event.payload.text ?? "");
        if (!txt) return;
        setTranscript((t) => (t ? `${t.trimEnd()} ${txt}` : txt));
        setCommittedSegments(event.payload.index ?? 0);
        const segs = event.payload.segments ?? [];
        if (segs.length > 0) {
          setTranscriptSegments((cur) => [...cur, ...segs]);
        }
        // Le brouillon courant est obsolète : il sera reconstruit au prochain partial.
        setLiveDraftSmoothed("");
        setLiveWords([]);
        setRevealedWordCount(0);
      });

      return [u1, u2, u3, u4];
    })();

    return () => {
      void setupPromise.then((unsubs) => {
        for (const u of unsubs) {
          u();
        }
      });
      if (partialDebounceRef.current) {
        clearTimeout(partialDebounceRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (liveStartedAt == null) {
      setLiveElapsed(0);
      return;
    }
    const id = setInterval(() => {
      setLiveElapsed(Math.floor((Date.now() - liveStartedAt) / 1000));
    }, 500);
    return () => clearInterval(id);
  }, [liveStartedAt]);

  // Hotkey global pour démarrer/arrêter le live sans avoir à revenir dans
  // l'application (utile quand une vidéo tourne en plein écran). On garde une
  // ref vers le dernier handler effectif pour ne pas avoir à ré-enregistrer
  // le shortcut à chaque changement de state.
  const liveToggleRef = useRef<() => void>(() => {});

  useEffect(() => {
    let registered = false;
    let cancelled = false;

    const setup = async () => {
      try {
        const already = await shortcutIsRegistered(LIVE_TOGGLE_SHORTCUT);
        if (already) {
          // Probable hot-reload : on libère pour ré-enregistrer proprement.
          await unregisterShortcut(LIVE_TOGGLE_SHORTCUT).catch(() => {});
        }
        if (cancelled) return;
        await registerShortcut(LIVE_TOGGLE_SHORTCUT, (event) => {
          // L'event est émis pour Pressed et Released — on n'agit que sur Pressed.
          if (event.state !== "Pressed") return;
          liveToggleRef.current();
        });
        registered = true;
      } catch (e) {
        console.warn("Hotkey global indisponible :", e);
      }
    };
    void setup();

    return () => {
      cancelled = true;
      if (registered) {
        void unregisterShortcut(LIVE_TOGGLE_SHORTCUT).catch(() => {});
      }
    };
  }, []);

  useEffect(() => {
    if (liveWords.length === 0) {
      return;
    }
    setRevealedWordCount(0);
    const id = setInterval(() => {
      setRevealedWordCount((c) => {
        if (c >= liveWords.length) {
          clearInterval(id);
          return c;
        }
        const next = c + 1;
        if (next >= liveWords.length) {
          clearInterval(id);
        }
        return next;
      });
    }, WORD_REVEAL_MS);
    return () => clearInterval(id);
  }, [liveTick, liveWords]);

  const flushPcmAcc = useCallback(async () => {
    const chunks = pcmAccRef.current;
    if (chunks.length === 0) {
      return;
    }
    pcmAccRef.current = [];
    let total = 0;
    for (const c of chunks) {
      total += c.length;
    }
    const merged = new Float32Array(total);
    let o = 0;
    for (const c of chunks) {
      merged.set(c, o);
      o += c.length;
    }
    const sourceRate = liveCaptureRef.current?.sourceRate;
    if (!sourceRate) {
      return;
    }
    // Corps de requête binaire brut (pas de wrapping JSON) : évite de
    // sérialiser ~3000 flottants en texte à chaque flush (5/s pendant toute
    // la session live). Le sample rate natif voyage en en-tête ; Rust
    // rééchantillonne vers 16 kHz via un resampler FFT (cf. live.rs).
    const bytes = new Uint8Array(merged.buffer, merged.byteOffset, merged.byteLength);
    try {
      await invoke("live_push_pcm_raw", bytes, {
        headers: { "X-Sample-Rate": String(sourceRate) },
      });
    } catch (e) {
      console.error(e);
    }
  }, []);

  const handlePickModel = async () => {
    try {
      const path = await invoke<string | null>("pick_whisper_model");
      if (path) {
        toast.success("Modèle enregistré", { description: path });
      }
      await refreshModel();
    } catch (e) {
      toast.error("Impossible de choisir le modèle", {
        description: String(e),
      });
    }
  };

  const handleStartBatch = async () => {
    try {
      const rec = await startRecording();
      setSession(rec);
      setRecording(true);
      toast.message("Enregistrement…", { description: "Cliquez sur Arrêter pour transcrire." });
    } catch (e) {
      toast.error("Micro refusé ou indisponible", { description: String(e) });
    }
  };

  const handleStopBatch = async () => {
    if (!session) {
      return;
    }
    setRecording(false);
    setTranscribing(true);
    try {
      const wavBytes = await session.stop();
      setSession(null);
      const result = await invoke<TranscriptionResult>("transcribe_wav", { wavBytes });
      const { text, segments } = result;
      setTranscript((prev) => (prev ? `${prev}\n\n${text}` : text));
      // Mode batch : on remplace les segments par ceux de cette transcription.
      // Cas d'usage typique : un fichier = une session, pas d'agrégation à faire.
      setTranscriptSegments(segments ?? []);
      toast.success("Transcription terminée");
    } catch (e) {
      toast.error("Échec de la transcription", { description: String(e) });
    } finally {
      setTranscribing(false);
    }
  };

  const handleStartLive = async () => {
    try {
      setLiveDraftSmoothed("");
      setLiveWords([]);
      setCommittedSegments(0);
      // Reset segments si l'utilisateur démarre depuis un transcript vide.
      // Sinon on conserve (cas : enchaîner une 2e session sur le même doc).
      if (!transcript.trim()) {
        setTranscriptSegments([]);
      }
      await invoke("live_start", { sessionBase: transcript });

      if (liveSource === "system") {
        await invoke("system_audio_start", {
          deviceId: selectedOutputId || null,
        });
        setLiveRecording(true);
        setLiveStartedAt(Date.now());
        toast.message("Flux temps réel — son système", {
          description:
            "WASAPI loopback. Texte validé toutes les ~28 s ; arrêter pour finaliser la queue.",
        });
        return;
      }

      pcmAccRef.current = [];
      const handle = await startLiveCapture((pcm) => {
        pcmAccRef.current.push(pcm);
      });
      liveCaptureRef.current = handle;
      pushIntervalRef.current = setInterval(() => {
        void flushPcmAcc();
      }, LIVE_PUSH_INTERVAL_MS);
      setLiveRecording(true);
      setLiveStartedAt(Date.now());
      toast.message("Flux temps réel — micro", {
        description:
          "Brouillon ~1,2 s (fenêtre 4 s). Texte validé toutes les ~28 s ; arrêter pour finaliser la queue.",
      });
    } catch (e) {
      try {
        await invoke<string>("live_stop");
      } catch {
        /* ignore */
      }
      toast.error("Impossible de démarrer le flux", { description: String(e) });
    }
  };

  const handleStopLive = async () => {
    setLiveStopping(true);

    if (liveSource === "system") {
      try {
        await invoke("system_audio_stop");
      } catch (e) {
        console.error(e);
      }
    } else {
      if (!liveCaptureRef.current) {
        setLiveStopping(false);
        return;
      }
      if (pushIntervalRef.current) {
        clearInterval(pushIntervalRef.current);
        pushIntervalRef.current = null;
      }
      await flushPcmAcc();
      try {
        await liveCaptureRef.current.stop();
      } catch (e) {
        console.error(e);
      }
      liveCaptureRef.current = null;
    }

    setLiveRecording(false);
    setLiveStartedAt(null);
    try {
      await invoke<string>("live_stop");
      toast.success("Session live terminée");
    } catch (e) {
      toast.error("Erreur à l’arrêt du flux", { description: String(e) });
    } finally {
      setLiveStopping(false);
    }
  };

  const handleCopy = async () => {
    if (!transcript) {
      return;
    }
    await navigator.clipboard.writeText(transcript);
    toast.success("Copié dans le presse-papiers");
  };

  const handleSave = async () => {
    if (!transcript) {
      return;
    }
    try {
      const path = await invoke<string | null>("save_transcript_file", { text: transcript });
      if (path) {
        toast.success("Fichier enregistré", { description: path });
      }
    } catch (e) {
      toast.error("Enregistrement annulé ou erreur", { description: String(e) });
    }
  };

  // ---- Export sous-titres (SRT / VTT) ----
  const handleExportSubtitles = useCallback(
    async (format: "srt" | "vtt") => {
      if (transcriptSegments.length === 0) {
        toast.warning("Aucun timestamp disponible", {
          description:
            "Démarrez une session live ou transcrivez un fichier WAV pour générer des segments timestampés.",
        });
        return;
      }
      const content =
        format === "srt"
          ? segmentsToSrt(transcriptSegments)
          : segmentsToVtt(transcriptSegments);
      try {
        const path = await invoke<string | null>("save_transcript_file", {
          text: content,
          suggestedName: `transcription.${format}`,
          extension: format,
          filterLabel: format === "srt" ? "SubRip" : "WebVTT",
        });
        if (path) {
          toast.success(`${format.toUpperCase()} enregistré`, { description: path });
        }
      } catch (e) {
        toast.error("Échec de l'export", { description: String(e) });
      }
    },
    [transcriptSegments],
  );

  const modelOk = Boolean(modelStatus?.resolved_path);

  // Auto-save périodique du transcript courant. On garde une ref vers la
  // dernière valeur pour éviter de re-créer l'intervalle à chaque frappe.
  const transcriptRef = useRef("");
  const liveRecordingRef = useRef(false);
  useEffect(() => {
    transcriptRef.current = transcript;
  }, [transcript]);
  useEffect(() => {
    liveRecordingRef.current = liveRecording;
  }, [liveRecording]);

  useEffect(() => {
    const id = setInterval(() => {
      const text = transcriptRef.current;
      if (!text.trim()) return;
      void invoke("autosave_session", {
        text,
        liveWasActive: liveRecordingRef.current,
      }).catch((e) => {
        // Silencieux — l'auto-save ne doit pas polluer l'UI.
        console.warn("autosave failed:", e);
      });
    }, AUTOSAVE_INTERVAL_MS);
    return () => clearInterval(id);
  }, []);

  // Synchronise la ref consommée par le hotkey global avec l'état React.
  // Placé ici (après la définition de modelOk) pour respecter l'ordre des
  // déclarations const sans hoisting.
  useEffect(() => {
    liveToggleRef.current = () => {
      if (!modelOk) {
        toast.warning("Hotkey ignoré", {
          description: "Aucun modèle Whisper configuré.",
        });
        return;
      }
      if (liveStopping) return;
      if (liveRecording) {
        void handleStopLive();
      } else {
        void handleStartLive();
      }
    };
  });

  const displayedLiveWords = liveWords.slice(0, revealedWordCount).join(" ");
  const hasLiveDraft = Boolean(liveDraftSmoothed) || liveWords.length > 0;
  const recordingNow = liveMode ? liveRecording : recording;
  const isLocked = recording || liveRecording || liveStopping;

  // Mode Pin : layout densifié (topbar 28px, FAB rec, transcript text-xs).
  if (isPinned) {
    return (
      <TooltipProvider>
        <div className="flex h-screen flex-col bg-background text-foreground">
          <PinTopBar
            recording={recordingNow}
            liveElapsed={liveElapsed}
            onTogglePin={togglePin}
            onMenu={() => setOpenDialog("settings")}
            onStop={() => {
              if (liveMode && liveRecording) void handleStopLive();
              else if (recording) void handleStopBatch();
            }}
          />
          <main className="relative flex-1 overflow-hidden">
            {hasLiveDraft ? (
              <div className="absolute inset-x-0 top-0 z-10 border-b bg-card/80 px-2 py-1 text-[11px] text-muted-foreground backdrop-blur-sm">
                <span className="line-clamp-1">
                  {displayedLiveWords || liveDraftSmoothed || "…"}
                </span>
              </div>
            ) : null}
            <Textarea
              placeholder={modelOk ? "Texte transcrit…" : "Configurez un modèle."}
              className="h-full w-full resize-none rounded-none border-0 bg-transparent px-2 py-2 text-xs leading-relaxed shadow-none focus-visible:ring-0"
              value={transcript}
              onChange={(e) => setTranscript(e.target.value)}
            />
            {!recordingNow ? (
              <button
                type="button"
                onClick={() => {
                  if (!modelOk) return;
                  if (liveMode) void handleStartLive();
                  else void handleStartBatch();
                }}
                disabled={!modelOk}
                title={modelOk ? "Démarrer" : "Aucun modèle actif"}
                className="absolute right-3 bottom-3 inline-flex size-10 items-center justify-center rounded-full bg-primary text-primary-foreground shadow-lg transition-all hover:scale-105 active:scale-95 disabled:opacity-50"
              >
                <span className="inline-block size-3 rounded-full bg-current" />
              </button>
            ) : null}
          </main>

          <ModelDialog
            open={openDialog === "models"}
            onOpenChange={(o) => setOpenDialog(o ? "models" : null)}
            onModelActivated={() => void refreshModel()}
            onPickCustom={() => void handlePickModel()}
          />
          <VadDialog
            open={openDialog === "vad"}
            onOpenChange={(o) => {
              setOpenDialog(o ? "vad" : null);
              if (!o) void refreshVadStatus();
            }}
          />
          <AudioDialog
            open={openDialog === "audio"}
            onOpenChange={(o) => setOpenDialog(o ? "audio" : null)}
            liveMode={liveMode}
            onLiveModeChange={setLiveMode}
            liveSource={liveSource}
            onLiveSourceChange={setLiveSource}
            systemAvailable={systemAvailable}
            systemOutputs={systemOutputs}
            selectedOutputId={selectedOutputId}
            onSelectedOutputIdChange={setSelectedOutputId}
            locked={isLocked}
          />
          <SettingsDialog
            open={openDialog === "settings"}
            onOpenChange={(o) => setOpenDialog(o ? "settings" : null)}
            modelPath={modelStatus?.resolved_path ?? null}
            onRestoreSession={() => loadRecoveryAndPrompt(false)}
          />
        </div>
      </TooltipProvider>
    );
  }

  // Mode standard.
  return (
    <TooltipProvider>
      <div className="flex h-screen flex-col bg-background text-foreground">
        <TopBar
          modelLabel={modelStatus?.resolved_path ?? null}
          vadActive={vadActive}
          vadInstalled={vadInstalled}
          liveSource={liveSource}
          liveMode={liveMode}
          onOpenModels={() => setOpenDialog("models")}
          onOpenVad={() => setOpenDialog("vad")}
          onOpenAudio={() => setOpenDialog("audio")}
          onOpenSettings={() => setOpenDialog("settings")}
          openDialog={openDialog}
        />

        <main className="flex min-h-0 flex-1 flex-col gap-2 overflow-hidden p-2.5">
          {modelStatus && !modelOk ? (
            <button
              type="button"
              onClick={() => setOpenDialog("models")}
              className="rounded-md border border-destructive/40 bg-destructive/10 px-2.5 py-1.5 text-left text-[11px] text-destructive hover:bg-destructive/15"
            >
              Aucun modèle actif —{" "}
              {modelStatus.configured_path
                ? "chemin précédent introuvable. Cliquez pour configurer."
                : "cliquez pour télécharger un modèle."}
            </button>
          ) : null}

          {hasLiveDraft ? (
            <div className="rounded-md border border-dashed bg-muted/30 p-2.5">
              <p className="mb-1 text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
                Brouillon (fenêtre courante)
              </p>
              {liveDraftSmoothed ? (
                <p className="line-clamp-2 text-xs text-muted-foreground">
                  {liveDraftSmoothed}
                </p>
              ) : null}
              {liveWords.length > 0 ? (
                <p className="mt-1 text-sm leading-relaxed text-foreground">
                  {displayedLiveWords}
                  {revealedWordCount < liveWords.length ? (
                    <span className="ml-0.5 inline-block h-3.5 w-0.5 animate-pulse bg-primary align-middle" />
                  ) : null}
                </p>
              ) : null}
            </div>
          ) : null}

          {transcribing ? (
            <div className="rounded-md border bg-muted/20 px-2.5 py-1.5">
              <p className="text-[11px] text-muted-foreground">Transcription…</p>
              <div className="mt-1 h-1 w-full overflow-hidden rounded-full bg-muted">
                <div className="h-full w-1/3 animate-pulse rounded-full bg-primary" />
              </div>
            </div>
          ) : null}

          <Textarea
            placeholder={
              modelOk
                ? "Le texte final apparaît ici."
                : "Configurez d'abord un modèle Whisper (clic sur le chip 'Aucun modèle')."
            }
            className="min-h-0 flex-1 resize-none font-sans text-sm leading-relaxed"
            value={transcript}
            onChange={(e) => setTranscript(e.target.value)}
          />
        </main>

        <BottomBar
          liveMode={liveMode}
          recording={recording}
          liveRecording={liveRecording}
          liveStopping={liveStopping}
          transcribing={transcribing}
          modelOk={modelOk}
          hasTranscript={Boolean(transcript)}
          hasSegments={transcriptSegments.length > 0}
          liveElapsed={liveElapsed}
          committedSegments={committedSegments}
          onStartBatch={() => void handleStartBatch()}
          onStopBatch={() => void handleStopBatch()}
          onStartLive={() => void handleStartLive()}
          onStopLive={() => void handleStopLive()}
          onCopy={() => void handleCopy()}
          onSaveTxt={() => void handleSave()}
          onExportSrt={() => void handleExportSubtitles("srt")}
          onExportVtt={() => void handleExportSubtitles("vtt")}
          pinned={windowMode === "pin"}
          onTogglePin={togglePin}
        />

        <ModelDialog
          open={openDialog === "models"}
          onOpenChange={(o) => setOpenDialog(o ? "models" : null)}
          onModelActivated={() => void refreshModel()}
          onPickCustom={() => void handlePickModel()}
        />
        <VadDialog
          open={openDialog === "vad"}
          onOpenChange={(o) => {
            setOpenDialog(o ? "vad" : null);
            if (!o) void refreshVadStatus();
          }}
        />
        <AudioDialog
          open={openDialog === "audio"}
          onOpenChange={(o) => setOpenDialog(o ? "audio" : null)}
          liveMode={liveMode}
          onLiveModeChange={setLiveMode}
          liveSource={liveSource}
          onLiveSourceChange={setLiveSource}
          systemAvailable={systemAvailable}
          systemOutputs={systemOutputs}
          selectedOutputId={selectedOutputId}
          onSelectedOutputIdChange={setSelectedOutputId}
          locked={isLocked}
        />
        <SettingsDialog
          open={openDialog === "settings"}
          onOpenChange={(o) => setOpenDialog(o ? "settings" : null)}
          modelPath={modelStatus?.resolved_path ?? null}
          onRestoreSession={() => loadRecoveryAndPrompt(false)}
        />
      </div>
    </TooltipProvider>
  );
}
