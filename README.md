# Voice Scribe Local

Application desktop **Tauri 2** : enregistrement micro, transcription **100 % locale** avec **Whisper** (GGML via [whisper-rs](https://crates.io/crates/whisper-rs)), interface **React + shadcn/ui** (style épuré).

- Aucune API cloud pour la voix ni pour l’inférence.
- Pas de télémétrie intégrée.
- L’audio est traité en mémoire (pas de fichier WAV temporaire persistant côté Rust).

## Mode temps réel (quasi streaming)

Dans l’UI, choisissez **Temps réel** puis **Démarrer le flux**.

- **Principe** : Whisper n’est pas un STT « streaming » natif ; l’app ré-transcrit une **fenêtre glissante** des **~4 dernières secondes** d’audio, toutes les **~1,5 s**, avec un **prompt de contexte** (texte déjà dans la zone + dernière fenêtre) pour stabiliser la langue.
- **Événements** : le backend émet `live:partial` (brouillon) puis `live:done` à l’arrêt avec une passe sur **tout** l’audio capturé (texte ajouté au transcript validé).
- **Rendu « anticorruption »** : côté interface, **préfixe stable (LCP)** entre deux brouillons, **normalisation Unicode**, filtre de caractères de contrôle, **debounce** des mises à jour, et **révélation mot à mot** à partir de la découpe par espaces (pas les tokens internes Whisper).
- **Charge CPU** : une inférence toutes les 1,5 s sur plusieurs secondes d’audio peut être lourde sur machine modeste ; préférez un modèle `base` / `small` adapté à votre CPU.

## Prérequis (build)

- [Node.js](https://nodejs.org/) (LTS recommandé)
- [Rust](https://rustup.rs/) stable
- **Windows** : [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) (charges de travail C++ pour compiler whisper.cpp via CMake)

## Modèle Whisper (GGML)

1. Téléchargez un fichier `ggml-*.bin` depuis le dépôt Hugging Face officiel des modèles whisper.cpp :  
   [https://huggingface.co/ggerganov/whisper.cpp/tree/main](https://huggingface.co/ggerganov/whisper.cpp/tree/main)  
   Exemples : `ggml-base.bin`, `ggml-small.bin` (meilleure qualité, plus lourd).

2. **Vérification d’intégrité (recommandé)** : après téléchargement, comparez le **SHA256** affiché sur la page du fichier (ou celui publié par la source) avec un calcul local :
   ```powershell
   certutil -hashfile .\ggml-base.bin SHA256
   ```

3. Dans l’application : **Choisir le modèle…** et pointez vers le `.bin`. Le chemin est enregistré sous le répertoire de configuration de l’app (`AppConfig` / identifiant `com.admin.voice-scribe-local`).

**Autres options de résolution du modèle** (sans UI), par priorité :

1. Variable d’environnement `WHISPER_MODEL_PATH` = chemin absolu vers le `.bin`.
2. Modèle fourni dans les **ressources Tauri** (`bundle.resources`, voir ci-dessous) : `models/ggml-tiny.bin`, `ggml-base.bin` ou `ggml-small.bin`.
3. Même noms à côté de l’exécutable ou dans `models/` (dossier portable ou copie manuelle).

« Compiler le modèle » signifie ici **inclure le fichier GGML déjà quantifié** (téléchargé upstream) — ce dépôt ne ré-entraîne pas le réseau Whisper.

## Développement

```bash
cd voice-scribe-local
npm install
npm run tauri dev
```

## Build release

```bash
npm run tauri build
```

Sorties typiques :

- Exe : `src-tauri/target/release/voice-scribe-local.exe`
- Installateurs : `src-tauri/target/release/bundle/msi/` et `bundle/nsis/`

### Build portable (dossier + modèle)

Pour un dossier prêt à copier (clé USB, partage réseau) **sans installateur** :

```powershell
cd voice-scribe-local
# Exemple : modèle local + vérification SHA256 (recommandé pour une URL)
.\scripts\build-portable.ps1 -ModelPath "C:\chemin\ggml-tiny.bin" -ExpectedSha256 "VOTRE_HASH"
# Ou téléchargement direct (Hugging Face, lien « resolve » vers le .bin)
.\scripts\build-portable.ps1 `
  -ModelUrl "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin" `
  -ExpectedSha256 "VOTRE_HASH"
# Archive ZIP en plus du dossier
.\scripts\build-portable.ps1 -ModelPath ".\ggml-tiny.bin" -Zip
# Sans modèle (équivalent : lancer .\scripts\build-portable.ps1 seul → avertissement + pas de .bin)
.\scripts\build-portable.ps1 -SkipModel
```

Sortie : `dist-portable/VoiceScribeLocal/` contient `voice-scribe-local.exe`, les **`.dll`** du même répertoire que l’exe release, et `models\ggml-*.bin` si vous avez fourni un modèle.

**Tailles indicatives** (ordre de grandeur, selon version upstream) : `tiny` ~75 Mo, `base` ~140 Mo, `small` ~460 Mo — le ZIP ajoute peu de marge hors compression du binaire.

**WebView2** : le runtime **Evergreen** doit être présent sur la machine cible (Windows 10/11 récents l’ont en général). Ce n’est pas embarqué dans le dossier portable.

### Modèle dans l’installeur (bundle Tauri)

Le fichier `src-tauri/tauri.conf.json` mappe `resources/models/` → ressources d’app sous `models/`. Placez un `ggml-*.bin` dans `src-tauri/resources/models/` **avant** `npm run tauri build` pour l’inclure dans MSI/NSIS. Les fichiers `*.bin` ne sont pas versionnés (voir `resources/models/.gitignore`). Détails : `src-tauri/resources/models/README.md`.

## Sécurité (secure by design)

- Capabilities Tauri : `core:default`, `core:event:allow-listen` (écoute des événements `live:*` depuis le backend), `dialog:default` (pas d’`opener`, pas de FS arbitraire côté front).
- **CSP** renforcée dans `src-tauri/tauri.conf.json` (pas de scripts externes).
- Transcription : **Whisper** dans le processus Rust ; langue forcée côté modèle sur **français** (`set_language(Some("fr"))`) — adaptez dans `src-tauri/src/lib.rs` si besoin multilingue strict.

## Licence

Le code de ce projet est fourni tel quel pour usage personnel. Vérifiez les licences de **whisper.cpp**, **shadcn/ui** et des polices (Geist) selon votre distribution.
