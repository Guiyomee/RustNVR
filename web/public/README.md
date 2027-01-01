# Fichiers statiques de l'interface

Servis tels quels par le serveur (dossier `public/` de Vite, copié dans
`dist/`). Ils sont publics (pas d'authentification) et ne contiennent aucune
donnée.

## Icônes et application installable (PWA)

- `favicon.svg`, `favicon-32.png`, `apple-touch-icon.png` : icônes d'onglet.
- `manifest.json` : manifeste de l'application installable (nom, couleurs,
  `display: standalone`, icônes). Servi en `application/json` (accepté par les
  navigateurs comme manifeste) ; nommé `.json` et non `.webmanifest` car
  `mime_guess` ne connaît pas cette extension et renverrait
  `application/octet-stream`. Chemins **relatifs** (`start_url: "."`, icônes
  sans `/`) pour fonctionner aussi derrière l'ingress Home Assistant.
- `icon-192.png`, `icon-512.png` : icônes du manifeste (`purpose: any`).
- `icon-maskable-512.png` : icône `purpose: maskable` (le logo centré avec une
  marge, pour qu'Android ne le rogne pas).

Les icônes viennent du logo du projet (`rustnvr-icone-*.png`). Pour les
régénérer depuis les sources du logo (512 et 1024 px) avec ffmpeg :

```sh
# icône 192 (any) depuis le 512
ffmpeg -y -i rustnvr-icone-512.png -vf 'scale=192:192:flags=lanczos' icon-192.png
# icône 512 (any) : copie directe
cp rustnvr-icone-512.png icon-512.png
# maskable : logo réduit à 392 px, centré sur un fond uni #1C2128
ffmpeg -y -f lavfi -i 'color=c=0x1C2128:s=512x512' -i rustnvr-icone-1024.png \
  -filter_complex '[1:v]scale=392:392:flags=lanczos[l];[0:v][l]overlay=(W-w)/2:(H-h)/2' \
  -frames:v 1 icon-maskable-512.png
```
