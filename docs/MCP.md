# MCP : points bloquants et impactants

Analyse préalable à l'ajout d'un serveur **MCP** (Model Context Protocol) dans
RustNVR, faite sur la RC `v2026.12.02-rc.2` (branche `beta`, commit
`5cac88f`). C'était la liste de ce qu'il fallait changer pour le faire
proprement ; tout est fait sur la branche `feat/mcp` (voir « État » plus bas
et l'[ADR 0002](adr/0002-mcp.md)).

Objectif : un assistant IA (Claude Desktop, Claude Code, Home Assistant,
n8n…) consulte et pilote RustNVR — caméras, événements, images,
enregistrements, réglages — avec les mêmes droits que le compte de son jeton
d'API, réglé depuis le **menu IA → onglet MCP**.

## Choix retenus

| Sujet | Choix |
|---|---|
| Transport | **Streamable HTTP** intégré au serveur Axum, `POST /api/v1/mcp`, sans état (pas de session MCP, réponses JSON, pas de flux SSE) ; plus un **pont stdio** `rustnvr mcp` pour les clients qui ne parlent que stdio |
| Authentification | **Jeton d'API** existant (`Authorization: Bearer rnvr_…`), créé dans Compte → Jetons ; pas de nouveau mécanisme |
| Périmètre | **Lecture + actions + administration**, par niveaux (`read`, `act`, `admin`) choisis dans l'interface, avec une liste noire que rien ne lève |
| Interface | Onglets « Reconnaissance \| MCP » en haut de la page IA (menu IA, `/ai?tab=mcp`) ; l'ancien lien `/settings?section=ai` y redirige |
| SDK | **JSON-RPC écrit à la main** (ADR 0002) : `rmcp` 3.13 tirait trop de dépendances pour quelques méthodes ; deux générations du protocole servies (2026-07-28 sans état, et `initialize` des versions 2025-11-25 / 06-18 / 03-26) |
| Sans compte | MCP exige une base **et** au moins un compte (sinon 404, capability `mcp` à `false`) |

## État

- [x] 1. Droits par outil : `/api/v1/mcp` dans `viewer_may`, niveaux
  `read`/`act`/`admin` plafonnés par le compte et les réglages
  (`mcp/authz.rs`).
- [x] 2. Portée par caméra : `Principal::sees` dans chaque outil, même
  message que pour une caméra inconnue, listes filtrées.
- [x] 3. Journal : `/mcp` hors de `audited()`, lignes `mcp:<outil>` pour
  `act`/`admin` ; `GET /audit?action=mcp:`.
- [x] 4. Logique REST extraite en fonctions `pub(crate)` (événements,
  vignettes, captures, journaux, statistiques, signets, protections,
  time-lapses, export, suppression, enregistrements, stockage) ou
  `NvrControl` ; aucun appel interne du routeur.
- [x] 5. Pas d'OAuth, documenté (ADR 0002, docs/AI.md, SECURITY.md).
- [x] 6. Sans base ni compte : pas de MCP (`mcp_available`).
- [x] 7. Événement manuel : `NvrControl::manual_event` partagé avec MQTT +
  `POST /api/v1/cameras/{id}/events`.
- [x] Configuration `McpConfig`, `mcp.ui.toml` (0600, sauvegarde),
  `/mcp/settings`, capabilities `mcp` / `mcp_available`.
- [x] Interface : onglets « Reconnaissance | MCP », `McpSettings.tsx`,
  démo, traductions ; `Category` corrigé.
- [x] Sécurité : liste noire testée, deux temps pour `delete_events` et
  `reboot_camera`, plaques au niveau `admin`, sémaphore des images,
  `PUT /mcp/settings` refusé aux jetons.
- [x] Pont stdio `rustnvr mcp` (`--token-env`, `--ca-file`, `--insecure`).
- [x] Documentation : API_CONTRACT.md, docs/AI.md, ARCHITECTURE.md,
  SECURITY.md, CHANGELOG.md.
- [ ] Essai à la main avec l'inspecteur MCP et Claude Code sur un vrai
  serveur.

## Points bloquants

Sans ces changements, le MCP ne peut pas respecter les droits existants.

### 1. Les droits sont décidés par méthode HTTP et par chemin

`require_auth` (`crates/rustnvr-api/src/auth.rs`) autorise une requête selon
sa méthode et son chemin : `viewer_may` (lecteur = `GET` + quelques `POST`),
`admin_only_read`, refus des jetons `read_only` hors `viewer_may`. Or MCP
passe **tout** par un seul `POST /api/v1/mcp` dont le corps JSON-RPC dit ce
qui est demandé.

Conséquences si rien ne change :
- un compte lecteur ou un jeton en lecture seule est refusé (403) même pour
  lire la liste des caméras ;
- à l'inverse, laisser passer ce chemin sans autre contrôle donnerait à un
  lecteur les outils d'administration.

**À faire** : ajouter `/api/v1/mcp` à `viewer_may` (le middleware garde
l'authentification, le contrôle d'origine et le blocage des comptes/jetons),
puis **autoriser outil par outil** dans le module MCP à partir du
`Principal` : niveau de l'outil (`read` / `act` / `admin`), `admin()`,
`read_only`, et le niveau maximal choisi dans les réglages MCP. Un outil
refusé n'apparaît pas dans `tools/list` et répond une erreur s'il est appelé.

### 2. La portée par caméra ne voit pas le corps JSON-RPC

`path_camera` lit la caméra dans le chemin (`/cameras/{id}…`,
`/recordings/{dest}/{caméra}/…`, `/ai/captures/{caméra}/…`) pour répondre 404
à un lecteur limité. Dans `tools/call`, la caméra est un argument.

**À faire** : chaque outil qui prend une caméra appelle `Principal::sees` et
répond comme pour une caméra inexistante ; chaque outil qui renvoie une
liste (caméras, événements, statistiques, stockage, signets, protections)
filtre avec `auth::scope` / `auth::sees`, comme les handlers REST. Tests
obligatoires avec un lecteur limité à une caméra.

### 3. Le journal d'activité ne saurait pas ce qui a été fait

`audited()` écrit une ligne par requête qui modifie, nommée d'après le
chemin : chaque appel MCP (même une lecture) deviendrait
`POST /api/v1/mcp`, sans dire quel outil.

**À faire** : exclure `/mcp` de `audited()` et écrire soi-même, pour chaque
outil de niveau `act` ou `admin`, une ligne `mcp:<outil>` (compte, adresse,
statut) via `ApiState::audit`. Les lectures ne sont pas journalisées, comme
les `GET`.

### 4. La logique métier est dans les handlers Axum

Les handlers (`detection.rs`, `routes.rs`, `timelapse.rs`, `protect.rs`…)
mélangent extraction HTTP, contrôle des droits et logique. Un outil MCP ne
peut pas les appeler directement.

Deux voies, à choisir par outil :
- **extraire** la logique dans des fonctions `pub(crate)` prenant
  `&ApiState` + `&Principal` + arguments typés, appelées par le handler REST
  et par l'outil (préférable, testable) ;
- **réutiliser `NvrControl`** (`control.rs`) quand l'opération y est déjà
  (`set_detection_paused`, `set_camera_paused`, `ptz_*`, `set_ai`,
  `make_timelapse`, `reboot_camera`…).

À éviter : rappeler le routeur en interne (`tower::ServiceExt::oneshot`)
sans passer par `require_auth` — les contrôles de droits seraient sautés.

### 5. Pas d'OAuth : pas de connecteur distant claude.ai

Les connecteurs distants de claude.ai et la spécification d'autorisation MCP
attendent OAuth 2.1, et un serveur joignable depuis Internet. RustNVR n'a
pas d'OAuth et SECURITY.md déconseille de l'exposer à Internet.

**Conséquence** : la cible est le réseau local / le VPN — Claude Desktop et
Claude Code (en-tête `Authorization` ou pont stdio), Home Assistant, n8n,
l'inspecteur MCP. OAuth est hors périmètre ; à documenter clairement.

### 6. Sans base de données, pas de MCP

Sans base, il n'y a ni comptes ni jetons (ancien mode HTTP Basic avec
`web.username`). Le MCP exige la base : capability `mcp` à `false` et onglet
« Non disponible » sinon. Le pont stdio peut accepter Basic, mais un compte
avec double authentification le refuse déjà : documenter « utilisez un
jeton ».

### 7. L'événement manuel n'existe que sur MQTT

`manual_event` est derrière le trait de `rustnvr-mqtt`
(`<préfixe>/<caméra>/event/create`), sans route REST. Un outil
`create_manual_event` demande de rendre cette opération accessible à
`rustnvr-api` (méthode sur `NvrControl` qui appelle la même implémentation
dans `rustnvr-app/src/nvr/detection.rs`) — idéalement avec une route REST
documentée en même temps, pour garder MCP et REST alignés.

## Points impactants

### Configuration et persistance
- Nouvelle structure `McpConfig` dans `rustnvr-core::config`
  (`enabled`, `level`, `disabled_tools`, `max_image_px`), validée comme le
  reste (toutes les erreurs en une fois), désactivée par défaut.
- Fichier géré `MANAGED_MCP_FILE = "mcp.ui.toml"` écrit comme
  `mqtt_store.rs` (atomique, 0600), lu au démarrage, et **ajouté à la liste de
  `rustnvr-app/src/backup.rs`** (sinon perdu à la restauration).
- `NvrControl::mcp()` / `set_mcp()` + `GET` / `PUT /api/v1/mcp/settings`
  (administrateurs ; ajouter le chemin à `admin_only_read`).
- `CapabilitiesDto::mcp` (base présente + MCP activé).

### Contrat et miroirs
- DTO dans `dto.rs` **et** `web/src/types/api.ts` (ils évoluent ensemble).
- API_CONTRACT.md : la route, ses règles d'accès, la liste des outils et
  leurs niveaux ; retirer « Aucune pour l'instant » des routes prévues si
  besoin.
- ARCHITECTURE.md (tableau des crates/modules, sécurité), SECURITY.md
  (« un jeton d'API faisant plus que permis » couvre aussi le MCP),
  docs/AI.md (section MCP : configuration des clients), CHANGELOG.md
  section « Non publiée ».

### Interface
- `SettingsPage.tsx` : la section `ai` affiche `Tabs`/`Segmented`
  (`components/ui/Tabs.tsx`) « Reconnaissance | MCP », onglet lu dans
  `?tab=` ; `AiSettings` inchangé dans le premier onglet.
- Nouveau `components/settings/McpSettings.tsx` : activer, niveau maximal,
  outils désactivés, adresse de l'endpoint (avec le préfixe d'ingress
  éventuel exclu : le MCP ne passe pas par l'ingress Home Assistant),
  commandes prêtes à copier, lien vers la création d'un jeton, derniers
  appels (journal d'activité filtré sur `mcp:`).
- Règles FRONTEND.md : appels uniquement dans `api/endpoints.ts`, chaque
  bouton désactivé dit pourquoi (`disabledReason`), aucun mot en dur
  (`en.json` **et** `fr.json`, `npm run i18n`), source démo
  (`data/demo/`) à compléter sans appeler l'API.
- Défaut existant à corriger au passage : `'mqtt'` figure deux fois dans le
  type `Category` de `SettingsPage.tsx` (et l'indentation de ses premières
  lignes est cassée).

### Sécurité
- **Liste noire dure**, quel que soit le niveau : comptes, mots de passe,
  double authentification, jetons, restauration de sauvegarde, installation
  de mise à jour, arrêt/redémarrage du système, création/suppression de
  caméras et de points de stockage (secrets). Un jeton ne gère déjà pas
  `/auth/*` ni `/users*` : le MCP ne doit pas rouvrir ces portes.
- Outils destructifs (`delete_events`, `reboot_camera`…) : annotation
  `destructiveHint: true` et deux temps — `preview` (ce qui partira), puis
  `confirm: true` obligatoire.
- Aucun secret dans les réponses : URL RTSP, identifiants, adresses de
  webhooks et mots de passe MQTT jamais renvoyés (réutiliser `masked()` et
  les DTO publics).
- **Injection de consignes** : noms de caméras, de zones, plaques, messages
  du journal sont des données saisies par des humains ou des caméras ; les
  renvoyer comme données structurées, jamais comme texte d'instruction.
- Plaques d'immatriculation et propriétaires (`known_plates`) : données
  personnelles ; ne les renvoyer qu'au niveau `admin` ou derrière un
  réglage explicite.
- `cross_origin()` couvre déjà l'exigence MCP de vérifier `Origin`
  (rebinding DNS) ; le garder actif pour `/mcp`.
- Limiter le débit et la concurrence des outils coûteux (captures et
  vignettes lancent FFmpeg) : sémaphore borné, comme les autres files.

### Données renvoyées
- Images (capture, vignette) en contenu `image` base64, redimensionnées à
  `max_image_px` ; refuser au-delà d'une taille plafond.
- Vidéos : jamais en binaire ; renvoyer un lien (`export_clip` →
  `/api/v1/exports/{file}`, qui demande l'authentification ; ou l'adresse
  publique des clips d'événements quand ils sont activés).
- Horodatages en millisecondes Unix comme l'API, mais ajouter une forme
  ISO 8601 lisible pour le modèle ; accepter des dates ISO en entrée.
- Messages d'erreur du serveur en français, comme le reste de l'API.

### Pont stdio
- Sous-commande `rustnvr mcp --url … --token-env RUSTNVR_TOKEN` dans
  `rustnvr-app/src/main.rs` (`clap`), avec `reqwest` déjà présent : lit un
  message JSON-RPC par ligne sur stdin, le poste, écrit la réponse sur
  stdout ; tous les journaux sur stderr (stdout est réservé au protocole).
- Accepter un certificat auto-signé uniquement avec une option explicite
  (`--insecure` ou `--ca-file`).

## Vérification attendue

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd web && npm run build && npm run i18n
npx @modelcontextprotocol/inspector   # puis http://127.0.0.1:8080/api/v1/mcp + Bearer
claude mcp add --transport http rustnvr http://127.0.0.1:8080/api/v1/mcp \
  --header "Authorization: Bearer rnvr_…"
```
