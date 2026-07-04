# Modèles Whisper (GGML) — ressources Tauri (optionnel)

Ce dossier sert à **inclure un fichier `ggml-*.bin` dans l’installeur** (MSI / NSIS / etc.) lorsque vous lancez `npm run tauri build`.

## Fichiers attendus

Noms reconnus par l’application (priorité : `tiny` → `base` → `small`) :

- `ggml-tiny.bin`
- `ggml-base.bin`
- `ggml-small.bin`

À la compilation, le bundler copie le contenu de ce dossier vers les **ressources** de l’app sous `models/`. Le backend résout ensuite le chemin via `BaseDirectory::Resource`.

## Où télécharger

Dépôt Hugging Face officiel whisper.cpp :  
[https://huggingface.co/ggerganov/whisper.cpp/tree/main](https://huggingface.co/ggerganov/whisper.cpp/tree/main)

## Intégrité

Après téléchargement, vérifiez le **SHA256** (page du fichier sur Hugging Face ou outil de confiance) :

```powershell
Get-FileHash .\ggml-tiny.bin -Algorithm SHA256
```

## Build CI sans `.bin`

Le dépôt ignore `*.bin` (voir `.gitignore` ici). Tant qu’au moins un fichier non ignoré reste présent (ce `README.md`), la configuration `bundle.resources` du projet peut rester active sans casser le build : **seuls les `.bin` que vous placez localement** seront embarqués.

Pour un **dossier portable** (clé USB) sans modifier l’installeur, préférez le script `scripts/build-portable.ps1` à la racine du projet.
