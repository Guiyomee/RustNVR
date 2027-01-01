# Interface Web de RustNVR

Application React + TypeScript compilée en fichiers statiques (`web/dist`),
servis par le serveur Axum de RustNVR. Il n'y a pas de serveur Node en
production.

## Démarrer

Prérequis vérifiés : Node.js 24 et npm 11 (sur Windows, Node.js 24.19).

```sh
cd web
npm ci            # ou npm install
npm run build     # vérifie les types (tsc) puis produit web/dist
```

Puis lancer RustNVR depuis la racine du dépôt (`web.static_dir = "web/dist"`
par défaut) et ouvrir `http://127.0.0.1:8080`.

Développement avec rechargement à chaud (l'API est relayée vers un `rustnvr`
en cours d'exécution, par défaut `http://127.0.0.1:8080`) :

```sh
cd web
RUSTNVR_URL=http://127.0.0.1:8080 npm run dev
```

`npm run typecheck` vérifie les types sans construire.

## Technologies

| Outil | Version | Rôle |
|---|---|---|
| React | 19.3.1 | rendu |
| TypeScript | 7.0.2 | typage strict (`noUncheckedIndexedAccess`) |
| Vite | 8.3.5 | build et serveur de développement |
| Tailwind CSS | 4.3.3 | styles, thème dans `src/index.css` |
| lucide-react | 1.66.0 | icônes |

Pas de bibliothèque de graphiques, de routage ni de composants : un routeur
History de 70 lignes (`src/lib/router.tsx`), des graphiques SVG/CSS et des
composants maison suffisent. 42 paquets npm au total.

Taille du build (mesurée) : bundle principal 265 Ko (83 Ko gzip), CSS
32 Ko (7 Ko gzip) ; chaque page autre que le centre de contrôle est chargée à la
demande (2 à 6 Ko gzip).

## Architecture

```
src/
  types/api.ts          miroir des DTO Rust (crates/rustnvr-api/src/dto.rs)
  api/client.ts         unique point d'appel HTTP : délais, erreurs typées (ApiError, UnavailableError)
  api/endpoints.ts      routes existantes uniquement
  api/ws.ts             WebSocket avec reconnexion (backoff exponentiel + gigue)
  state/liveStore.ts    état temps réel immuable + useSyncExternalStore, notifications
  data/source.ts        interface DataSource
  data/liveSource.ts    source réelle : API + WebSocket, repli en polling 10 s
  data/demo/            source DÉMO isolée (données fictives déterministes)
  data/DataContext.tsx  choix de la source, capacités du serveur, hooks useLive/useCapability
  hooks/                useAsync (annulation), useInView (chargement paresseux), useStorage…
  components/
    layout/             AppLayout, Sidebar, Topbar, Logo
    ui/                 Button (+ buttonClass), Card/CardHeader/PageHeader/Badge, StatCard, Sparkline, Meter, StatusIndicator,
                        Modal/ConfirmDialog, Tabs/Segmented, Popover, Field (+ INPUT), Toaster,
                        Loading/Skeleton/Empty/Error/Unavailable
    cameras/            CameraCard/CameraGrid, CameraPlayer, CameraForm, ZoneEditor, MotionPanel (sections des réglages de détection), CameraSettings (onglet Réglages)
    events/             EventCard, EventRow
    timeline/           Timeline (réutilisable), TimelineCard, useTimelineData, periods
    playback/           RecordingPlayer (HLS : hls.js chargé à la demande, HLS natif, ou fichier par fichier)
    storage/            StorageCard (occupation de chaque point de stockage) ; la page Stockage réunit état, points et rétention, seuil d'alerte, historique (`/settings?section=storage` y mène)
    backup/             page Sauvegarde : BackupStatus (état global, règle 3-2-1 en une ligne, « Nouvelle sauvegarde »), JobCard (une carte par tâche), PassphraseForm (nom de l'installation, phrase secrète), words.ts (phrases « Vidéos, images et configuration → … ») ; logique pure dans lib/backup.ts (testée par tests/backup.test.ts)
    settings/           SettingsSection, StorageSettings (points de stockage, rétention ; affiché par la page Stockage), MqttSettings, BackupSettings (`ConfigFile` : fichier de configuration téléchargé / analysé / restauré ; `ConfigPreview`) + BackupJobEditor (assistant en 5 étapes Quoi → Où → Quand → Conservation → Résumé, `TargetFields` et `Choice`) + RecoverySheet (feuille de secours imprimée dans une fenêtre à part) + RestorePanel (« Restaurer » sur une tâche ou « Ouvrir une sauvegarde… » : configuration via `ConfigPreview` de BackupSettings, base, vidéos par caméra et jours, images, progression ; champs de destination `TargetFields` partagés avec l'éditeur) + RcloneServices (« Services en ligne (rclone) » : liste, test, ajout par les questions génériques de rclone, OAuth en deux étapes ; destination « Service en ligne (rclone) » dans `TargetFields`) + VaultSettings (« Recevoir des sauvegardes » : origines, code montré une seule fois)
  pages/                Control (centre de contrôle), Cameras, CameraDetail, Events, Images, Timelapses, Playback, Wall, Ai, Backup, Storage, Settings, About
```

Règles :

- **Aucun appel `fetch` hors de `api/`.** Les pages passent par la
  `DataSource` du contexte.
- **Aucune route inventée.** Une fonction absente du serveur est signalée par
  `UnavailableError` (avec la route prévue, voir API_CONTRACT.md) et affichée
  par le composant `Unavailable`. Les capacités viennent de
  `GET /api/v1/capabilities`.
- **Chaque bouton agit ou explique pourquoi il est désactivé** (`disabledReason`,
  visible au survol et lu par les lecteurs d'écran).
- **Les données temps réel** (système, caméras) arrivent par WebSocket dans
  `LiveStore` ; les composants ne s'abonnent qu'à la tranche qu'ils lisent.

## Démo

La démo est une **construction à part** de l'interface, publiée sur GitHub
Pages (https://guiyomee.github.io/RustNVR/) : `npm run build:demo` écrit
`dist-demo/` (adresses sous `/RustNVR/`, `404.html` pour les liens directs),
`npm run dev:demo` la lance en développement. L'interface servie par RustNVR
n'a **pas** de mode démo : `DEMO_SITE` (`src/lib/build.ts`) vaut `false`, le
code et les photos de la démo n'y sont pas inclus (`?demo=1` ne fait rien).

Garanties :

- les données fictives sont dans `src/data/demo/` et ne sont jamais lues par
  la source réelle ; la démo n'appelle jamais l'API (ni l'écran de connexion) ;
- bandeau orange permanent avec un lien « Installer RustNVR », badge « Mode
  démo » dans la barre latérale,
  « (démo) » dans les noms et les états, badge DÉMO sur chaque image ;
- les images de démonstration sont des photos fixes libres de droits (CC0,
  Wikimedia Commons, `public/demo/`, crédits dans `public/demo/CREDITS.md`)
  portant la mention « Image fixe · démo », jamais une fausse vidéo (dessin SVG
  si une photo manque) ;
- les enregistrements fictifs n'ont pas de fichier : la lecture est
  désactivée avec une explication.

## Direct vidéo

`CameraPlayer` est le seul endroit où le direct est rendu ; il monte
`LivePlayer` (fMP4 par WebSocket + Media Source Extensions,
`/api/v1/cameras/{id}/live`) uniquement si la caméra est en ligne, **visible à
l'écran** (`useInView`) et l'onglet affiché (`usePageVisible`) : une caméra
cachée ne coûte ni réseau, ni décodage, ni travail serveur.

`LivePlayer` vérifie le codec avec `MediaSource.isTypeSupported` avant de
créer le tampon (message explicite sinon, typiquement H.265), suit le bord du
direct (saut si plus de 1,5 s de retard), purge le tampon au-delà de 10 s
derrière la lecture, se reconnecte avec backoff (1 s → 15 s) et relance la
connexion si rien n'arrive pendant 10 s. Si l'image arrive mais que rien de
plus ne devient lisible pendant 3 s (`SILENT_TRACK_MS` : piste son annoncée
mais vide), il se reconnecte sans le son. Le badge « LIVE » n'apparaît que
lorsque l'image défile réellement.

**Conversion H.264.** Si le navigateur ne décode pas le codec reçu (H.265 dans
Firefox, ou Edge sans l'extension HEVC) et que le serveur annonce
`capabilities.live_transcode`, `LivePlayer` se reconnecte avec
`?transcode=h264`, retient ce choix pour la session (pas de nouvel essai
inutile) et affiche le badge « converti H.264 ». Les vignettes utilisent le
sous-flux ; la page d'une caméra propose « Sous-flux / Principal (HD) ».

**Détection en pause.** Si une caméra a `motion.paused`, un bandeau en haut
de chaque page le dit, avec « Reprendre » (`PUT /api/v1/detection/pause`) pour
un administrateur ; l'état du NVR passe à « Détection en pause » et l'onglet
Détection d'une caméra le rappelle. Les événements `manual` sont libellés
« Manuel » (cartes, liste, marqueurs de la timeline).

**WebRTC (faible latence, expérimental).** Si `capabilities.live_webrtc`, la
page d'une caméra propose « Standard / Faible latence ». `WebrtcPlayer` est un
client WHEP minimal : transceiver vidéo en réception seule (et audio, en grand,
quand la caméra a un son Opus enregistré : bouton son, coupé au départ), attente de la fin
du rassemblement des candidats ICE (2 s au plus), `POST
/api/v1/cameras/{id}/live/webrtc` avec l'offre SDP, puis
`setRemoteDescription`. Le badge « WEBRTC » distingue ce mode. Si ICE échoue
ou ne se connecte pas en 15 s (pas de chemin UDP direct vers le serveur), un
message invite à revenir au direct standard ; pas de bascule automatique. Le
choix n'est pas mémorisé : chaque ouverture de la page repart en standard.
Les vignettes du centre de contrôle restent en MSE.

Mesuré dans Edge (Chromium) contre une source H.264 720p 25 i/s : lecture
continue, environ 0,5 s de vidéo en tampon devant la position de lecture.

## Centre de contrôle

Une entrée de menu (`/`), deux onglets (`ControlTabs`, des liens : chaque
onglet garde son adresse) : « Direct » (`ControlPage`) et « Lecture »
(`PlaybackPage`, `/playback`). Conception :
`docs/superpowers/specs/2026-12-31-centre-de-controle-design.md`.

- Grille : `CameraGrid` / `CameraCard`, flux par défaut du serveur (secondaire
  quand il existe), rien n'est décodé côté serveur ; au téléphone
  `PhoneCameras`.
- Son par vignette : `heard` / `onToggleSound`, liste gardée par le
  navigateur (`rustnvr.control.sound`, vide au départ). Le son n'est demandé
  au serveur que pour une caméra écoutée (`CameraPlayer sound`, `LivePlayer
  sound` : le lecteur suit la page et n'affiche pas son propre bouton).
- Zoom numérique : `ZoomFrame` (molette, pincement, glisser, double clic) et
  `ZoomControls` ; seule l'image est agrandie (`<video>` et éléments
  `data-zoom`, par la variable CSS `--zoom`), pas les boutons posés dessus.
  Calculs purs dans `lib/control.ts`, testés par `npm test`
  (`node --test tests/*.test.ts`, TypeScript lu par Node).
- Vue en grand : `/?camera=<id>` (`LiveFocus`), la grille est démontée ;
  Échap ou « Toutes les caméras » revient (retour de l'historique si elle a
  été ouverte depuis la grille), ← → changent de caméra. PTZ (`ptz` +
  `camera.ptz`), carte Haut-parleur, « Parler » sur l'image, événements 24 h
  et frise de la caméra.
- Bureau : `windowOf('/playback')` vaut `/`, Direct et Lecture partagent une
  fenêtre ; le mur garde la sienne (`pageEntry` donne titre et icône des
  pages hors menu).

## Lecture des enregistrements

`RecordingPlayer` lit les segments MP4 fragmentés servis par
`/api/v1/recordings/…` (requêtes Range). Vérifié dans Edge (Chromium) contre
un serveur réel :

- positionnement à un instant donné, y compris au milieu d'un segment ;
- passage automatique au segment suivant, saut des trous ;
- vitesses ×1, ×2, ×4, ×8 (`playbackRate`) ;
- jusqu'à 4 caméras sur une horloge commune (la première pilote, les autres
  sont recalées au-delà de 1,5 s d'écart).

Les segments qui se suivent sont lus en HLS (hls.js, ou HLS natif sur Safari)
sans pause entre fichiers. **Le H.265 dépend du navigateur et du matériel** :
quand le navigateur ne le décode pas (`decodesHevc()`), le lecteur passe aux
copies H.264 faites par le serveur (`?transcode=h264`, fichier par fichier).

**Caméras reçues** d'un autre RustNVR (`camera.received_from`) : badge
`t('cameras.receivedFrom', { origin })` dans la liste des caméras, pas de
direct (la page de la caméra renvoie à ses enregistrements), absentes de
l'accueil et du mur (elles ne sont pas `enabled`) et des caméras qu'une
tâche de sauvegarde peut copier ; chronologie, lecture, export et
événements comme les autres.

## Mur d'écrans

`WallPage` (`/mur`, hors de la mise en page : ni menu ni bandeau ; plus dans
le menu après la 2027.01.01, ouvert par « Mur plein écran » du centre de
contrôle) : les caméras
choisies en direct sur tout l'écran. Réglages dans l'adresse
(`?cameras=a,b&cols=3&focus=0`), pour un favori de tablette ; par défaut toutes
les caméras actives, dans l'ordre du centre de contrôle. La caméra en
mouvement occupe 2 × 2 cases pendant le mouvement et 10 s après ; elle est
placée en tête par la propriété CSS `order`, sans déplacer les éléments
`<video>` (un `<video>` déplacé dans la page perd son flux). Verrou d'écran
(Wake Lock) quand le navigateur l'accepte ; rechargement de la page après
2 min sans connexion au serveur ; commandes affichées au mouvement de la
souris ou au toucher.

`ExportDialog` (bouton « Exporter ») : caméra, heures de début et de fin
(raccourcis 30 s à 15 min, « position actuelle »), case « Convertir en H.264 »
cochée d'office pour une caméra H.265 si le navigateur ne la décode pas.
`POST /cameras/{id}/export` prépare le fichier ; le téléchargement démarre
ensuite par un lien `download` (le lien reste affiché 15 minutes).

## Mode « Bureau »

Paramètres → Interface → Disposition (`rustnvr.desktop`, gardé par le
navigateur, écrans d'au moins 1024 px) : les pages s'ouvrent dans des
fenêtres. Code dans `components/desktop/` et `lib/desktop.ts`.

- Chaque fenêtre est un `<iframe>` de l'interface elle-même : la page garde
  son adresse, sa mise en page suit la largeur de la fenêtre et ses
  changements non enregistrés sont les siens. Les pages ne changent donc pas.
- Bureau et fenêtres se parlent par `postMessage` (même origine et cadre
  attendu vérifiés). Un lien vers une autre page ouvre sa fenêtre
  (`setOpener` du routeur) ; une fenêtre par page, et une par caméra.
- Fluidité : un cadre est préparé d'avance avec le code des pages ; déplacer
  ou redimensionner modifie l'élément directement, sans rendu React. Un cadre
  n'est jamais déplacé dans le DOM (il se rechargerait).
- Une fenêtre réduite, ou derrière une fenêtre agrandie, coupe son son tout
  de suite et sa vidéo après 5 s.
- Le serveur sert la page en `X-Frame-Options: SAMEORIGIN` ; un proxy qui
  impose `DENY` empêche ce mode (la fenêtre le dit).

## Événements et IA optionnelle

`EventCard` / `EventRow` affichent les objets reconnus (`event.objects`,
fournisseur d'IA optionnel) : étiquettes traduites (« Personne 87 % ») et
cadres dessinés sur la vignette à partir de `bbox` (fractions de l'image).
Les cases « Personne », « Véhicule », « Animal » de la page Événements sont
actives quand `capabilities.ai` est vrai ; elles filtrent côté navigateur les
événements chargés selon les étiquettes COCO (`liveSource.ts`,
`OBJECT_KINDS`). « Mouvement » coché affiche tous les événements.
La page IA (`/ai`, menu « IA », hors des Paramètres après la 2027.01.01 ;
`/settings?section=ai` y mène encore) relit les capacités après l'enregistrement
(`reloadCapabilities`), pour que ces cases suivent sans rafraîchir. Le
titre d'une carte est l'objet le plus sûr (`eventHeading` : « Voiture »),
sinon le type ; « Manuel » reste « Manuel ». Caméra, période et types sont
gardés dans `localStorage` (`useStoredValue`, clés `rustnvr.events.*`) ; une
caméra disparue revient à « Toutes », et sans IA seuls les types sans IA
restent cochés.

La page Sauvegarde (`/backup`, menu « Sauvegarde », administrateurs, hors
des Paramètres après la 2027.01.01 ; `/settings?section=backup` y mène
encore, et `windowOf` ouvre ces anciennes adresses dans la fenêtre de la
page en mode Bureau) montre en haut l'état global (`globalState` : tout va
bien / N en alerte / en cours / toutes arrêtées, dernière réussite, règle
3-2-1) et le bouton « Nouvelle sauvegarde » ; sans phrase secrète, la
première étape la demande. Onglets (`?tab=`) : Tâches (une `JobCard` par
tâche : pastille d'état `jobState`, dernière / prochaine, phrase de contenu
→ destination, erreur en clair, « Plus » pour les chiffres, Vérifier,
Tester, Supprimer), Restaurer (`RestorePanel` d'une tâche ou « Ouvrir une
sauvegarde… », puis « Fichier de configuration »), Destinations (lien vers
Stockage, `RcloneServices`), Recevoir (`VaultSettings`), Secours (phrase
secrète, feuille de secours). L'assistant remplace les onglets pendant la
création ou la modification ; une tâche enregistrée peut sauter à n'importe
quelle étape. Aucune route nouvelle : tout passe par `/backups`, `/backup`,
`/restore`, `/rclone` et `/vault`.

## Conventions des pages

Mêmes briques sur chaque page, pour un aspect de produit fini :

- **En-tête** : `PageHeader` (titre, une phrase de description, actions
  principales à droite qui passent dessous sur un écran ou une fenêtre
  étroite) ; l'icône de l'entrée du menu est ajoutée d'elle-même
  (`NAV_ITEMS`, à partir de `sm`). Sections en `Card` + `CardHeader`, ou
  `SettingsSection` dans les réglages.
- **Boutons** : `Button` en quatre variantes, une seule `primary` par zone,
  `secondary` pour les autres, `ghost` dans les barres d'outils, `danger`
  pour supprimer ; `buttonClass(variant, size)` donne le même aspect à un
  `<Link>` ou à un `<a download>`. Icône seule : `IconButton` (`label`
  obligatoire, affiché au survol). Focus clavier visible partout.
- **Champs** : `Field` (libellé au-dessus, une ligne d'aide, ou l'erreur en
  rouge à sa place) et `INPUT` pour l'aspect ; survol, focus (cadre et halo
  `accent`), `aria-invalid` et désactivé sont donnés à tous les champs par
  `index.css`, quelles que soient leurs classes. Un formulaire est un
  `<form>` dont le bouton principal est `type="submit"` (Entrée envoie).
- **États** : `LoadingState` (le seul indicateur de chargement) ou
  `Skeleton` (cases grises `.skeleton` à la taille de ce qui arrive, sans
  saut) ; `EmptyState` (icône dans un cercle, une phrase, et `action` quand
  une action remplit la liste) ; `ErrorState` toujours avec `onRetry`
  (`reloadPage` pour l'état temps réel du serveur).
- **Confirmations** : `ConfirmDialog` (`danger` pour une suppression), jamais
  `window.confirm` pour une action simple (il en reste pour les questions en
  deux temps de « Recevoir » et de la restauration de la base).
- **Retours** : `source.store.notify(level, message)` ; `Toaster` (dans
  `AppLayout` et le bureau, pas dans les fenêtres, qui envoient leurs
  messages au bureau) affiche les nouveaux 5 s, trois au plus, dans un coin ;
  la cloche les garde.
- **Menu** : `NAV_ITEMS` porte son groupe (`NAV_GROUPS` : Surveillance,
  Système) ; barre latérale, tiroir du téléphone, menu Applications et icônes
  du bureau suivent le même ordre. La page active est marquée par une barre
  en plus de la couleur.
- Ombres : `--shadow-card` (cartes), `--shadow-pop` (fenêtres, menus,
  messages), redéfinies en thème clair.

## Palette et visualisations

Thème clair (Paramètres → Interface → Thème : Sombre, Clair ou Système, retenu
par le navigateur, appliqué avant le premier affichage par `lib/theme.ts`) :
mêmes variables redéfinies sous `:root[data-theme="light"]`, textes à 4,5:1 au
moins sur les cartes.

Palette imposée (`src/index.css`), « salle de contrôle » depuis la
2026.11.11 (maquette « RustNVR — proposition d'interface ») : fonds `#0D0F12`
/ `#0A0C0E` (barre latérale), cartes `#14171B`, bordures `#252A31`, textes
`#E8EAED` / `#8B93A1` (5,8:1 sur les cartes), vert `#3FB97A`, orange
`#F59E0B`, rouge `#EF5350`, `info` bleu `#6FB7E8` (information, objets
reconnus). Polices : Inter Tight et JetBrains Mono (chiffres, heures) si
elles sont installées, sinon celles du système (rien n'est chargé depuis
Internet). Les couleurs d'état sont toujours accompagnées d'une icône ou
d'un libellé.

`accent` (boutons, sélection, liens, menu actif en `accent/15`) : cuivre
`#E08A4E` par défaut (`#A9521F` en thème clair), texte posé dessus
`on-accent` (`#1A1007`, 7:1). Chaque navigateur peut en choisir une autre
(Paramètres → Interface → Couleur : six couleurs ou une couleur libre,
`lib/accent.ts`, `localStorage` `rustnvr.accent`) : elle est ajustée à
chaque thème pour garder 4,5:1 sur les cartes, et `on-accent` devient noir
ou blanc selon ce qui se lit le mieux. Ces deux variables sont posées sur
`<html>` par `applyAccent()`, à chaque changement de thème.

Barre latérale : un rail d'icônes de 72 px (carrés de 48 px, Paramètres et
À propos en bas), dépliable avec les libellés et les titres des groupes
(un trait les sépare dans le rail). Barre du haut : date et
heure, état du NVR en pastille, CPU / RAM / GPU / vidéos en chiffres à
chasse fixe.

Logo (`components/layout/Logo.tsx`, même dessin que `public/favicon.svg`) :
un objectif à anneau cuivre `#C8642B` sur une tuile ardoise `#1C2128`, reflet
ivoire `#F4F1EC` ; couleurs fixes, identiques sur les deux thèmes. Dans le nom,
« NVR » est en `brand` : `#E08A4E` en thème sombre (6,6:1 sur `#111827`),
`#A9521F` en thème clair (5,4:1 sur blanc), le cuivre du logo étant trop peu
contrasté pour du texte de cette taille.

Application installable (PWA) : `public/manifest.json` (chemins relatifs pour
l'ingress Home Assistant, servi en `application/json`) et ses icônes
`public/icon-192.png`, `icon-512.png`, `icon-maskable-512.png`, liées dans
`index.html`. Génération des icônes et détails dans `public/README.md`.

Timeline : le temps enregistré est une piste vert sombre `recorded`
(`#2C3D33`), le mouvement des marques jaunes `motion` (`#F2C14E`) posées
dessus, les objets reconnus en `info` ; les événements sont des losanges
couleur texte. Le jaune et le vert sombre diffèrent nettement en luminosité
(lisibles aussi pour les daltoniens). Le curseur de lecture est blanc
plein, « maintenant » en tirets gris.

## Langues

Anglais, français ou une autre langue, choisie dans Paramètres → Interface →
Langue et retenue par le navigateur (`localStorage` `rustnvr.lang`) ;
changer de langue recharge la page. Sans choix, le navigateur prend sa
propre langue si un fichier existe pour elle, l'anglais sinon. Le code ne contient
**aucun mot** : chaque texte est une clé, `t('settings.backup')`, et ses
valeurs s'écrivent `{nom}` en second argument :
`t('deleteEventsDialog.deleteCount', { count })` (`lib/i18n.ts`, sans bibliothèque).

Les textes sont dans `src/locales/<code>.json` :
- `en.json` : la référence, seule langue compilée dans le code ; elle donne
  le texte de toute clé qu'une langue n'a pas, et son type (`MessageKey`)
  fait refuser par TypeScript une clé inconnue ;
- `fr.json` : complet, exigé ;
- les autres langues : partielles.

Sauf `en.json`, ces fichiers sont copiés tels quels dans `dist/lang/`, avec
la liste `dist/lang/index.json` (code, nom, textes traduits ; extension de
`vite.config.ts`, qui les sert aussi en développement), et chargés
seulement si on les choisit. Chaque fichier donne le nom de sa langue dans
la sienne (`language.name`, « Dansk »), affiché par le menu des langues
(`Intl.DisplayNames` à défaut). `<dossier de config>/lang/<code>.json`
(lus par `GET /languages`) passent devant pour les clés qu'ils ont.

La langue est chargée avant le reste (`main.tsx` attend `loadLanguage()`
puis importe `boot.tsx`), pour que les textes écrits hors des composants
suivent. Guide des traducteurs : `src/locales/README.md` (en anglais).

**Nouveau texte** : une clé `zone.nom` (le fichier ou la page qui
l'utilise, `common` si plusieurs), ajoutée à `en.json` **et** `fr.json`.
`npm run i18n` retire les clés que le code n'utilise plus et trie les
fichiers ; `npm run build` vérifie (`scripts/i18n.mjs check`) chaque `t()`
(clé connue, valeurs de ses `{nom}`), qu'aucune clé n'est inutilisée ni
absente de `fr.json`, et que les traductions ne cassent rien ({nom}
inconnu, HTML).

Dates et nombres suivent `locale()` (`fr-FR`, `en-GB` ou le code de la
langue) ; les jours de la semaine viennent d'`Intl`, les noms d'objets COCO
de `lib/objects.ts`. Les messages qui viennent du serveur (erreurs, journal)
restent en français.

## Accessibilité et performance

- navigation clavier (focus visible), `aria-current`, rôles `tablist`,
  `radiogroup`, `meter`, boîtes de dialogue natives `<dialog>` ;
- `prefers-reduced-motion` respecté ;
- vignettes et lecteurs chargés seulement à l'écran (IntersectionObserver) ;
- graphiques mis à jour au rythme du serveur (2 à 5 s), pas plus ;
- pas de polling quand le WebSocket est ouvert.

## Responsive

Vérifié par captures (Edge headless) à 1600 px et 492 px (largeur minimale
de la fenêtre headless), puis (Playwright, démo) à 1440 px et 390 px :
barre latérale repliable en bureau ; sous `lg` (1024 px), barre en bas
(`MobileNav` : Direct, Lecture, Événements, « Plus » qui ouvre le tiroir
avec toutes les pages) et logo à la place du bouton menu ; sous `md`
(768 px), le centre de contrôle passe à `PhoneCameras` (une caméra en grand en
direct, les autres en petit : direct du sous-flux H.264, sinon image
rafraîchie toutes les 15 s ; sans timeline) ;
cartes empilées, timeline défilable horizontalement. Essayé sur un vrai
smartphone le 25/11 (barre, « Plus », vue d'ensemble, filtres) ; pas sur une tablette.
