# IA optionnelle : reconnaissance d'objets

RustNVR fonctionne entièrement sans IA : la détection de mouvement compare
des images, sans reconnaître ce qui bouge. En option, l'image de chaque
événement de mouvement peut être envoyée à un **fournisseur de
reconnaissance d'objets**, qui indique ce qu'elle contient (personne,
voiture, chien…).

**Désactivée par défaut. Aucun modèle n'est fourni ni téléchargé par
RustNVR.**

## Fournisseurs

| Fournisseur | État |
|---|---|
| Intégré : modèle YOLOX (ONNX) exécuté par RustNVR (`onnx`) | implémenté ; vérifié sur 32 images réelles (voir ci-dessous) |
| Intégré sur **Google Coral** (Edge TPU, USB ou PCIe) : modèle SSD exécuté par TensorFlow Lite (`edgetpu`) | implémenté ; vérifié sur un Coral USB dans un LXC Proxmox (11 ms par image) |
| API HTTP DeepStack / CodeProject.AI Server (`deepstack_http`) | implémenté ; API vérifiée contre CodeProject.AI Server 2.9.5 (module YOLOv5 6.2, Windows) et un serveur simulé. **CodeProject.AI n'est plus maintenu** : préférez l'IA intégrée ou le Coral |

`deepstack_http` envoie l'image à `POST <url>/v1/vision/detection`
(formulaire multipart : champ `image`, `min_confidence`, et `api_key` si
configuré) et lit `predictions` (`label`, `confidence`, `x_min`…`y_max`).
C'est l'API de CodeProject.AI Server (port
32168 par défaut) et de DeepStack (projet qui n'est plus maintenu). Ces
serveurs s'installent séparément, sur la même machine ou une autre plus
puissante ; reportez-vous à leur documentation.

## IA intégrée (`onnx`) : sans autre programme

RustNVR peut exécuter lui-même un modèle de détection **YOLOX** au format
ONNX, avec l'un de ces deux moteurs :

- **ONNX Runtime** (2026.11.10), quand sa bibliothèque est installée
  à côté de RustNVR : l'archive Debian / Proxmox livre `libonnxruntime.so`
  1.32.0 (version officielle de Microsoft, tirée de son paquet PyPI,
  empreinte vérifiée par `scripts/fetch-onnxruntime.sh`, licence MIT) dans
  `/usr/local/lib/rustnvr/`. Elle est chargée au démarrage, rien n'est lié à
  la compilation. **2 à 4 fois plus rapide** que tract sur le même processeur,
  avec les mêmes détections (voir « Mesures »).
- **tract** (pur Rust : ni Python, ni DLL), le moteur de secours : sans la
  bibliothèque, si elle ne se charge pas (le journal dit pourquoi), ou avec
  `RUSTNVR_ORT_LIB=off`.

Sur une carte graphique NVIDIA ou Intel : voir « Carte graphique (GPU) »
plus bas.

Ordre de recherche de la bibliothèque : `RUSTNVR_ORT_LIB` (un chemin, ou
`off`), `../lib/rustnvr/libonnxruntime.so` à côté du programme,
`/usr/local/lib/rustnvr/`, `/usr/lib/rustnvr/`. Le moteur utilisé est écrit
dans le journal (« object recognition model loaded … engine=ONNX Runtime
threads=4 ») et affiché dans Paramètres → IA (« Calcul : CPU · ONNX
Runtime »).

ONNX Runtime répartit une image sur **tous les cœurs que RustNVR a le droit
d'utiliser** (ceux d'un LXC, d'une limite Docker `cpus` ou d'une affinité,
pas ceux de la machine) : le temps dépend donc du nombre de cœurs (YOLOX-m
sur le LXC : 790 ms avec 2 cœurs, 320 ms avec 4), alors que tract n'en prend
qu'un. `RUSTNVR_AI_THREADS=3` (dans `/etc/rustnvr/rustnvr.env`) en fixe le
nombre, par exemple pour laisser un cœur libre et limiter la chauffe d'un
Raspberry Pi (82 °C après une minute d'analyses sur ses 4 cœurs). Entre deux
images, ses fils ne tournent pas à vide (réglage par défaut d'ONNX Runtime
coupé : il consomme du processeur pour rien sur une machine partagée).

Aucun modèle n'est fourni avec le programme. Le plus simple :
Paramètres → Intelligence artificielle → « Intégrée » → **Télécharger**
(YOLOX-nano, 3,7 Mo, licence Apache-2.0) : le serveur le récupère depuis la
publication officielle, vérifie son empreinte SHA-256
(`c789161e…a0b7d`) et l'enregistre dans `<data_dir>/models/` ; cliquez
ensuite sur « Enregistrer ». Ou à la main :

```sh
mkdir -p /var/lib/rustnvr/models
curl -L -o /var/lib/rustnvr/models/yolox_nano.onnx \
  https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_nano.onnx
```

```toml
[ai]
provider = { type = "onnx", model = "/var/lib/rustnvr/models/yolox_nano.onnx" }
min_score = 0.5
labels = ["person"]
```

L'interface propose trois modèles de la même publication, au choix dans une
liste (téléchargés à la demande, empreinte SHA-256 vérifiée). Mesurés sur les
mêmes 32 images réelles (jour et nuit), un cœur de processeur de bureau,
personnes comptées à partir de 50 % :

| Modèle | Fichier | Temps par image | Mémoire (programme d'essai) | Ce qu'il a trouvé |
|---|---|---|---|---|
| YOLOX-nano | 3,7 Mo | 34–54 ms (médiane 38) | 34 Mo | personnes de jour ; rate la personne de nuit (0,42) et le chien |
| YOLOX-tiny | 20 Mo | 101–126 ms (médiane 105) | 70 Mo | plus de choses, mais trois fausses personnes (le chien, deux images de jardin vide) |
| YOLOX-s | 36 Mo | 392–460 ms (médiane 413) | 110 Mo | toutes les personnes (nuit comprise, 0,66), le chien reconnu, aucune fausse personne |

YOLOX-s est le meilleur compromis ; nano reste le choix des petites machines
(N100 : temps probablement doublés, non mesuré). L'analyse n'a lieu que sur
les images des mouvements détectés (5 au plus par événement) et des passages
de ligne vérifiés.

Les plus gros modèles sont aussi proposés. Mesurés sur 5 images (photos de
la démo), un i5-11600K ; un i5-6500 met environ 1,5 fois plus de temps (s y
mesure ≈ 0,5 s par image). mAP : précision moyenne publiée par YOLOX sur les
80 types d'objets (plus haut = plus juste) :

| Modèle | Fichier | mAP | Temps par image | Mémoire |
|---|---|---|---|---|
| YOLOX-s | 36 Mo | 40,5 | ≈ 355 ms | 120 Mo |
| YOLOX-m | 101 Mo | 47,2 | ≈ 830 ms | 240 Mo |
| YOLOX-l | 217 Mo | 50,1 | ≈ 1,6 s | 440 Mo |
| YOLOX-Darknet53 | 255 Mo | 48,0 | ≈ 2,0 s | 560 Mo |
| YOLOX-x | 396 Mo | 51,5 | ≈ 3,2 s | 800 Mo |

Sur les mêmes voitures, m est nettement plus sûr de lui que s (0,87–0,89
contre 0,74–0,78) ; l et x ajoutent peu pour beaucoup plus de calcul, et
Darknet53 est plus lent que l et moins juste. Sans carte graphique, m est le
plus gros raisonnable ; le mieux est de comparer sur ses propres images avec
le rejeu (ci-dessous). Les modèles YOLOv5/YOLOv8 d'Ultralytics ne
sont pas pris en charge (sorties différentes, et licence AGPL).

Mesuré sur 32 images réelles d'une caméra extérieure (640×360, jour et nuit),
processeur de bureau, un seul cœur :

| | CodeProject.AI 2.9.5 (YOLOv5) | Intégré (YOLOX-nano) |
|---|---|---|
| Temps par image | 240–320 ms | **30–33 ms** |
| Chargement | serveur à part | 0,2 s au démarrage |
| Personnes réelles de jour | 0,82–0,88 | 0,68–0,76 |
| Seconde personne, plus petite | trouvée | manquée |
| Fausses « personnes » de nuit | nombreuses (jusqu'à 0,74) | une à 0,42 |

Le modèle intégré est moins sensible aux petits sujets mais bien plus
fiable la nuit ; `min_score = 0.5` lui convient mieux que 0,6.

La fonction est incluse par défaut à la compilation (fonctionnalité Cargo
`onnx`, +22 Mo sur le binaire) ; `cargo build --no-default-features` la
retire.

## Google Coral (`edgetpu`) : l'IA sur Edge TPU, sans autre programme

Un **Google Coral** (clé USB Accelerator, ou carte M.2 / Mini PCIe) analyse
une image en une dizaine de millisecondes en laissant le processeur libre.
RustNVR l'utilise directement, comme Frigate, sans CodeProject.AI ni Python :

- **TensorFlow Lite 2.17.1** (`libtensorflowlite_c.so`, licence Apache-2.0),
  compilé depuis les sources de TensorFlow par `scripts/build-tflite.sh` (il
  n'existe pas de version officielle de sa bibliothèque C), livré dans
  l'archive Debian / Proxmox et l'image Docker ;
- **libedgetpu 16.0** compilée pour TensorFlow 2.17.1
  ([feranick/libedgetpu](https://github.com/feranick/libedgetpu), le paquet
  qu'utilise Frigate, les paquets de Google n'étant plus mis à jour ; version
  « max », Edge TPU à pleine fréquence), empreinte SHA-256 vérifiée par
  `scripts/fetch-libedgetpu.sh`, livrée au même endroit ;
- le **modèle** SSDLite MobileDet COCO compilé pour l'Edge TPU (5,4 Mo,
  Apache-2.0, celui de Frigate, publié par Google dans
  [google-coral/test_data](https://github.com/google-coral/test_data)),
  téléchargé depuis Paramètres → IA, empreinte vérifiée.

Les deux bibliothèques sont chargées au démarrage, rien n'est lié à la
compilation : sans elles (ou sans Coral), seul ce fournisseur est
indisponible, avec la raison dans le journal et dans Paramètres → IA. Ordre de
recherche : `RUSTNVR_TFLITE_LIB` / `RUSTNVR_EDGETPU_LIB` (un chemin),
`../lib/rustnvr/` à côté du programme, `/usr/local/lib/rustnvr/`,
`/usr/lib/rustnvr/`, puis les dossiers du système (paquet `libedgetpu1-std`
ou `-max` installé à la main).

### Activer

Paramètres → Intelligence artificielle → **Google Coral (Edge TPU)** : le
cadre indique les bibliothèques trouvées, les Coral branchés et si RustNVR a
le droit de les ouvrir. **Télécharger** le modèle, choisir le Coral (le
premier trouvé, USB, PCIe), puis « Enregistrer et appliquer ». « Calcul :
Coral USB · Edge TPU » s'affiche ensuite, et le bouton **Analyser** montre
ce que le Coral voit sur une image d'une caméra.

```toml
[ai]
provider = { type = "edgetpu", model = "/var/lib/rustnvr/models/ssdlite_mobiledet_coco_qat_postprocess_edgetpu.tflite", device = "usb" }
min_score = 0.5
labels = ["person", "car"]
```

`device` : `usb`, `usb:0`, `usb:1` (le deuxième Coral USB), `pci`, `pci:0`,
ou absent (le premier trouvé) — les mêmes valeurs que Frigate. `cpu` fait
tourner TensorFlow Lite sur le processeur sans Coral, avec le modèle sans
`_edgetpu`
(`ssdlite_mobiledet_coco_qat_postprocess.tflite`), pour comparer ou essayer.
Autre modèle : tout modèle SSD compilé pour l'Edge TPU dont les sorties sont
celles de `TFLite_Detection_PostProcess` (boîtes, classes COCO, scores,
nombre), par exemple SSD MobileNet v2 COCO de la même publication. Les
modèles YOLO pour Edge TPU d'Ultralytics ne sont pas pris en charge (licence
AGPL).

Fonctionnement : l'image est redimensionnée à 320×320 (sans bandes, comme
pycoral et Frigate), analysée par le Coral, puis les objets passent les mêmes
filtres qu'avec les autres fournisseurs (confiance, objets, zones, nuit,
plaques). La lecture des plaques reste faite par ses deux petits modèles
ONNX sur le processeur.

**Un Coral ne sert qu'à un seul programme à la fois** : arrêtez Frigate ou
CodeProject.AI s'ils l'utilisent. Changer les réglages depuis l'interface
libère le Coral avant de le rouvrir. Si une analyse échoue (Coral débranché),
RustNVR le rouvre à une image suivante, en espaçant les essais (5 s, puis
jusqu'à 2 min) : le rebrancher suffit, sans redémarrer.

### Installer selon le cas

Le Coral USB **change d'identifiant USB à sa première utilisation**
(`1a6e:089a` « Global Unichip » avant, `18d1:9302` « Google » après) : les
règles et les transmissions ci-dessous couvrent les deux. Branchez-le sur un
port USB 3 ; il peut tirer 900 mA (hub alimenté si besoin) et chauffe :
laissez-lui de l'air.

**Debian, Ubuntu, Raspberry Pi OS (archive, `install.sh`)** : l'installation
copie TensorFlow Lite et libedgetpu dans `/usr/local/lib/rustnvr/`, installe
`libusb-1.0-0`, ajoute la règle udev `/etc/udev/rules.d/60-rustnvr-coral.rules`
(Coral USB au groupe `plugdev`) et met le compte `rustnvr` dans `plugdev`.
Débranchez et rebranchez le Coral après la première installation, puis
`systemctl restart rustnvr`. Coral PCIe / M.2 : installez son pilote
(`gasket-dkms`, voir [jnicolson/gasket-builder](https://github.com/jnicolson/gasket-builder)
pour les noyaux récents) ; `/dev/apex_0` appartient au groupe `apex`, dans
lequel `install.sh` met aussi le compte `rustnvr`.

**Proxmox (conteneur LXC)** : `rustnvr-lxc.sh --coral` (ou l'étape « Google
Coral » du menu, proposée quand un Coral est branché sur l'hôte) fait tout :
règle udev **sur l'hôte** (`MODE="0666"`, nécessaire à un conteneur non
privilégié), et dans `/etc/pve/lxc/<ctid>.conf` :

```
lxc.cgroup2.devices.allow: c 189:* rwm
lxc.mount.entry: /dev/bus/usb dev/bus/usb none bind,optional,create=dir
```

(tout le bus USB : le numéro du Coral change avec son identifiant). Pour un
Coral PCIe, `/dev/apex_0` est transmis de la même façon (numéro majeur de son
pilote, sur l'hôte). Un conteneur existant : ajoutez ces lignes et la règle
udev à la main, puis redémarrez le conteneur. Le Coral se branche sur l'hôte ;
il n'y a rien à installer pour lui dans le conteneur, à part RustNVR.

**Docker** : l'image contient TensorFlow Lite, libedgetpu et libusb.
Transmettez le bus USB (ou `/dev/apex_0`) et donnez au compte du conteneur
(uid 1000) le droit de l'ouvrir : règle udev sur l'hôte, avec `MODE="0666"`,
ou `GROUP="plugdev"` et le numéro de ce groupe dans `group_add`
(`getent group plugdev`) :

```yaml
    devices:
      - /dev/bus/usb:/dev/bus/usb   # Coral USB
      # - /dev/apex_0:/dev/apex_0   # Coral PCIe / M.2
    group_add:
      - "46"                        # plugdev de l'hôte, si la règle udev le donne à ce groupe
```

Règle udev de l'hôte (`/etc/udev/rules.d/60-rustnvr-coral.rules`, puis
`udevadm control --reload-rules && udevadm trigger`, et rebrancher le Coral) :

```
SUBSYSTEM=="usb", ATTRS{idVendor}=="1a6e", ATTRS{idProduct}=="089a", MODE="0666"
SUBSYSTEM=="usb", ATTRS{idVendor}=="18d1", ATTRS{idProduct}=="9302", MODE="0666"
```

(Fichier `packaging/udev/60-rustnvr-coral.rules` du dépôt : même chose avec
le groupe `plugdev`.)

**Home Assistant OS** : l'app RustNVR (dépôt
[RustNVR-HomeAssistant](https://github.com/Guiyomee/RustNVR-HomeAssistant))
doit déclarer l'accès USB pour voir un Coral ; à faire dans ce dépôt.

### Vérifier, dépanner

- Paramètres → IA, cadre « Google Coral » : « Bibliothèques absentes » donne
  la raison (fichier introuvable, version). Après une mise à jour depuis une
  version sans le Coral, « libtensorflowlite_c.so not found » : relancez
  `rustnvr-update` une fois (la première mise à jour s'est faite avec
  l'ancien script, qui ne copiait pas ces bibliothèques) ; un Coral en « accès refusé »
  n'est pas ouvrable par RustNVR (règle udev, groupe, transmission au
  conteneur) ; aucun Coral : il n'est pas visible du tout (branché ? bus USB
  transmis ?).
- Journal au démarrage : `object recognition model loaded … device=Coral USB
  · Edge TPU libraries=TensorFlow Lite 2.17.1 (…), libedgetpu …`.
- « no Coral (Edge TPU) found » : rien n'est vu par libedgetpu. « cannot open
  the Edge TPU among usb … » : vu mais occupé (Frigate, CodeProject.AI, un
  autre conteneur) ou interdit.
- « compiled for the Edge TPU: it needs the Coral » : `device = "cpu"` avec
  le modèle `_edgetpu` ; prenez le modèle sans `_edgetpu`.
- Sans Coral, l'exemple `edgetpu_check` du dépôt vérifie la chaîne :
  `cargo run --release -p rustnvr-ai --example edgetpu_check --features edgetpu -- [--device usb|cpu] modele.tflite image.jpg…`.

### Mesures

Avec un vrai Coral USB, dans un conteneur LXC Proxmox (28/11/2026) :
**11 ms par image** (bouton Analyser, « Calcul : Coral USB · Edge TPU »),
voitures reconnues jusqu'à 70 % ; Frigate annonce le même ordre (10 ms). Vérifié sans Coral, avec TensorFlow Lite 2.17.1 compilé par
`scripts/build-tflite.sh` et le modèle jumeau sans `_edgetpu` sur processeur
(4 cœurs virtuels) : 150 à 190 ms par image, et les résultats de référence
de pycoral (portrait de Grace Hopper : personne 0,71 et cravate 0,70 ; perroquet :
oiseau 0,80), la voiture des images de démo reconnue. MobileDet travaille sur
une image réduite à 320×320 : moins sûr que YOLOX-s sur les petits sujets
lointains, à comparer sur ses propres images avec le rejeu (ci-dessous).

## Activer

1. La détection de mouvement doit fonctionner (FFmpeg) et être activée sur
   les caméras concernées.
2. **Paramètres → Intelligence artificielle** : choisissez le fournisseur
   (« Intégrée » avec le chemin du modèle, « Google Coral » avec son modèle,
   ou « CodeProject.AI / DeepStack » avec l'adresse du serveur), la confiance minimale et les **objets à
   reconnaître**, puis « Enregistrer et appliquer ». C'est appliqué aussitôt,
   sans redémarrage ; un modèle introuvable est refusé avec la raison. Le
   bouton **Analyser** montre ce que l'IA voit sur une capture d'une caméra
   (cadres verts : gardés ; en pointillés : écartés par les réglages).
3. **Par caméra** (fiche de la caméra, onglet Détection) : cochez les objets
   qui comptent pour cette caméra (par exemple seulement « Personne » pour le
   jardin) ; rien de coché : tous ceux des réglages.
4. **Zones par objet** (même onglet, zone sélectionnée) : cochez les objets
   qui ne comptent **que dans cette zone**, par exemple « Personne » pour la
   zone Allée. Une personne n'est alors gardée que si le bas de son cadre (ses
   pieds) est dans une zone où « Personne » est cochée : quelqu'un qui passe
   sur le trottoir, même visible au-dessus de la haie, est ignoré. Les objets
   cochés dans aucune zone comptent dans toutes les zones. Avec des zones,
   rien ne compte en dehors (ni mouvement, ni objet reconnu) ; sans zone,
   toute l'image compte. Le nom de la zone est indiqué
   avec l'objet (« Personne 87 % (Allée) »), dans l'API et dans MQTT.

Les réglages saisis dans l'interface sont écrits dans `ai.ui.toml`, à côté de
`config.toml`, et remplacent sa section `[ai]`. On peut aussi tout régler
dans `config.toml` (redémarrage nécessaire) :

```toml
[ai]
provider = { type = "deepstack_http", url = "http://127.0.0.1:32168" }
min_score = 0.5          # confiance minimale (0..1)
# Plus exigeante la nuit (heure locale du serveur ; à cheval sur minuit si
# from est plus tard que to) : insectes, pluie et phares en infrarouge.
# when = "night_vision" : la nuit de chaque caméra est celle qu'elle filme
# (vision nocturne mesurée sur son image) ; les heures servent tant que ce
# n'est pas encore mesuré.
night = { min_score = 0.75, from = "20:00", to = "07:00" }
labels = ["person", "car", "dog", "cat"]   # vide : toutes les étiquettes
timeout_seconds = 10
```

Une clé d'API éventuelle se donne par variable d'environnement
(`api_key_env = "RUSTNVR_AI_KEY"`) ; une URL contenant un identifiant ou un
mot de passe est refusée.

## Fonctionnement

- La vignette de l'événement (prise 1 s après le début du mouvement, 640 px
  de large) est analysée, puis une nouvelle image toutes les
  `interval_seconds` (3 s) tant que le mouvement dure et que rien n'est
  reconnu, au plus `max_pictures` images (5) : une personne qui entre dans
  le champ après le début du mouvement est vue. Ensuite, tant que le
  mouvement dure encore, une image toutes les `watch_seconds` (30 s ; 0 :
  plus rien) : la pluie, le vent ou des phares font durer un mouvement de
  longues minutes (10 min de suite sur une sonnette en infrarouge sous la
  pluie, 21/11/2026), et quelqu'un qui passe pendant ce temps doit être vu.
  Avec YOLOX-m sur processeur (≈ 1,3 s par image), c'est ≈ 4 % d'un cœur par
  caméra concernée, seulement pendant ces mouvements. L'image où l'objet est
  reconnu devient la vignette de l'événement. Pas d'analyse en continu du flux.
- Les objets retenus (confiance ≥ `min_score`, étiquette dans `labels`)
  sont enregistrés avec l'événement : API (`objects`), WebSocket, message
  MQTT `event`, capteur Home Assistant « Personne » (`binary_sensor`, allumé
  pendant le mouvement), et interface (étiquettes et cadres sur la vignette ; filtres
  « Personne », « Véhicule », « Animal » de la page Événements).
- Si le fournisseur ne répond pas, l'événement est enregistré normalement,
  sans objets, et un avertissement est journalisé (sans l'URL). La détection
  et l'enregistrement ne dépendent jamais du fournisseur.
- Les images d'événements quittent RustNVR vers l'adresse configurée :
  gardez le fournisseur sur votre réseau (ou en HTTPS).

Format de réponse vérifié contre CodeProject.AI Server 2.9.5 sur 32 images réelles
d'une caméra ; de nuit, des objets sont parfois
vus à tort avec une confiance de 0,4 à 0,5 : `min_score = 0.6` est un bon
point de départ.

Vérifié (serveur simulé, mire en mouvement) :
requête conforme, filtres par étiquette et confiance, cadres convertis en
fractions de l'image, objets dans l'API, MQTT et l'interface, comportement
quand le fournisseur est arrêté.

## Lire les plaques d'immatriculation

Paramètres → Intelligence artificielle → « Lire les plaques
d'immatriculation » (`[ai] plates = true`), avec deux petits modèles à
télécharger depuis la même page (`<data_dir>/models/`, empreinte SHA-256
vérifiée) :

| Modèle | Rôle | Taille | Licence |
|---|---|---|---|
| YOLOv9-t 384 de [open-image-models](https://github.com/ankandrew/open-image-models) | trouve la plaque sur le véhicule | 7,8 Mo | MIT |
| CCT-S v2 de [fast-plate-ocr](https://github.com/ankandrew/fast-plate-ocr) | lit ses lettres et chiffres (plus de 60 pays) | 5,3 Mo | MIT |

Licences : code et poids sous MIT selon leur auteur (réponses dans les
tickets des deux dépôts) ; le détecteur a été entraîné avec une copie de
YOLOv9 (GPL-3.0) sur ≈ 11 000 photos collectées sur le web, le lecteur sur
≈ 600 000 plaques d'une collection privée. Pas d'AGPL ; les données
d'entraînement ne sont pas publiées. Rien n'est livré avec RustNVR :
l'utilisateur les télécharge.

Fonctionnement : quand la reconnaissance trouve une voiture, un camion, un
bus ou une moto (quel que soit le fournisseur, intégré ou HTTP), RustNVR
prend une image du **flux principal** (1920 pixels de large : celle du
sous-flux, 640 pixels, donne des plaques d'une trentaine de pixels),
découpe chaque véhicule (4 au plus, avec une marge de 15 %), y cherche la
plaque, puis la lit. La plaque (`"plate": "AB123CD"`, lettres et chiffres
sans tirets) s'ajoute à l'objet du véhicule : dans l'événement, l'API, MQTT
et les webhooks (`{plaque}`). Événements → « Plaque » cherche un morceau de
plaque (`GET /events?plate=AB-123`).

**Plaques connues** (même page, `[[ai.known_plates]]` avec `plate` et
`name`, 500 au plus) : une plaque lue qui en fait partie (tirets, espaces et
casse ignorés) porte son nom, `plate_owner` dans l'objet (« AB-123-CD
(Paul) » dans l'interface, `{plaque}` et `{objets}` des notifications,
MQTT). Gardées dans `ai.ui.toml`, donc dans les sauvegardes de la
configuration.

Une plaque n'est gardée que si elle est entière (pas coupée par le bord de
l'image), large d'au moins 60 pixels, longue d'au moins 5 caractères, et si
chaque caractère est lu avec une probabilité d'au moins 0,95 : mieux vaut
rien qu'une plaque fausse.

Essai (24/11, 89 photos libres de Wikimedia Commons avec des plaques
françaises, YOLOX-s pour les véhicules) : 86 lectures, une cinquantaine de
plaques différentes, toutes justes sauf deux lectures incomplètes (une
plaque cachée en partie par un poteau, une vieille plaque abîmée). Avant
les règles ci-dessus, au seuil 0,9 : une plaque coupée par le bord, un
chiffre mal lu (`3069SX25` pour `0069SX25`) et des plaques belges de
moins de 50 pixels douteuses. Temps pour lire les véhicules d'une image
(2 cœurs de la VM de test) : **146 ms** médiane avec ONNX Runtime, ≈ 950 ms
avec tract (image Docker), mêmes plaques lues avec les deux.
⚠ Pas encore essayé sur de vraies caméras : de nuit (infrarouge, reflets
de la plaque), en mouvement et de biais, la lecture sera moins bonne.

## Rejouer l'IA sur de vraies images

Paramètres → Intelligence artificielle → « Garder les images analysées » :
chaque image envoyée à l'IA (événements, passages de ligne vérifiés) est
gardée avec ce qu'elle y a trouvé, **même rien**, dans la destination par
défaut (dossier `.captures`, supprimé avec les vidéos au bout du même nombre
de jours). Quelques Mo par jour et par caméra.

Ensuite, « Rejouer l'IA » (même page) analyse de nouveau une journée avec
les réglages actuels et montre, image par image, ce qui change : « Avant :
rien · Maintenant : Personne 78 % ». Pour choisir un modèle (nano, tiny, s,
ou un fichier YOLOX plus gros), un score minimal ou des zones sur ses propres
images, sans attendre de nouveaux événements. 200 images au plus par rejeu.

Vérifié sur une instance de test : images gardées pendant un vrai événement
(mire GStreamer, deux images, rien trouvé), rejeu avec YOLOX-nano (photo d'un
parking : « rien » devient quatre voitures), noms de fichiers piégés refusés.

## Carte graphique (GPU)

La reconnaissance intégrée (`onnx`) peut calculer sur une **carte NVIDIA**
(CUDA) ou une **puce graphique Intel** (OpenVINO : iGPU d'un Core ou d'un
N100, Arc), avec les mêmes modèles YOLOX : ONNX Runtime y envoie le calcul
par son « execution provider ». Essai du 22/11 sur la puce Intel HD 530 d'un
i5-6500 avec OpenVINO : YOLOX-m en 151 ms au lieu de 343 ms sur le
processeur, qui reste libre.

Réglage : Paramètres → IA → Intégrée → **Calcul** (`accelerator` du
fournisseur) :

```toml
[ai]
provider = { type = "onnx", model = "/var/lib/rustnvr/models/yolox_m.onnx", accelerator = "auto" }
```

| `accelerator` | Où |
|---|---|
| `auto` (défaut) | carte NVIDIA, sinon puce Intel, sinon processeur : ce que la version d'ONNX Runtime installée et la machine permettent |
| `cpu` | le processeur |
| `cuda` | carte NVIDIA, sinon processeur (« Calcul : CPU · ONNX Runtime (GPU indisponible) » et la raison dans le journal) |
| `openvino` | puce Intel (`RUSTNVR_OPENVINO_DEVICE` : `GPU` par défaut, `GPU.1`, `NPU`, `CPU`), sinon processeur |

« Calcul : GPU NVIDIA · CUDA » ou « GPU Intel · OpenVINO » en haut de
Paramètres → IA, et le journal au démarrage (`object recognition model
loaded … device=GPU Intel · OpenVINO`), disent où les analyses tournent. Si
la carte ne répond pas, RustNVR calcule sur le processeur, sans s'arrêter.
OpenVINO garde les modèles compilés pour la puce dans
`<dossier du modèle>/openvino-cache` (sinon quelques secondes de compilation
à chaque démarrage). La lecture des plaques reste sur le processeur.

**Il faut la version d'ONNX Runtime de la carte** (une seule par
installation, à la place de celle du processeur ; x86-64 seulement) :

| Version | Contenu | Taille | Sur la machine |
|---|---|---|---|
| `cpu` (défaut, archive) | ONNX Runtime 1.32.0 de Microsoft | 34 Mo | rien |
| `openvino` | ONNX Runtime 1.24.1 d'Intel (paquet `onnxruntime-openvino`) avec OpenVINO 2025.4 et ses greffons CPU, GPU, NPU | 160 Mo | le pilote de calcul Intel (OpenCL), `/dev/dri` |
| `cuda` | ONNX Runtime 1.32.0 GPU de Microsoft et les bibliothèques NVIDIA qu'il demande : CUDA 13 (runtime, cuBLAS, cuFFT, cuRAND, NVRTC) et cuDNN 9, tirées des paquets PyPI de NVIDIA (licences NVIDIA dans `cuda/`) | 1,3 Go téléchargés, 2,2 Go installés | le pilote NVIDIA **580 ou plus récent**, une carte **Turing ou plus récente** (GTX 16xx, RTX 20xx et suivantes : CUDA 13 ne prend plus les Maxwell, Pascal, Volta) |

Toutes viennent de PyPI, empreintes SHA-256 fixées dans
`scripts/fetch-onnxruntime.sh`.

### Installer selon le cas

**Debian, Ubuntu (archive)** :

```sh
rustnvr-update --gpu openvino     # ou --gpu cuda ; --gpu cpu pour revenir
```

(`install.sh --gpu …` à la première installation.) Le choix est gardé par
les mises à jour suivantes, qui ne retéléchargent que si la version change.
`--gpu openvino` installe aussi le pilote de calcul Intel : le paquet
`intel-opencl-icd` du système (Ubuntu), sinon les paquets d'Intel
(Debian 13 n'en a pas), ceux que prend Frigate, empreintes vérifiées par
`scripts/fetch-intel-compute.sh` : version actuelle (Core 11e génération et
après, N100, Arc) et ancienne (Core 6e à 10e génération). Pour NVIDIA, le pilote
s'installe à part (paquet `nvidia-driver` 580+ ou celui de NVIDIA) ;
`nvidia-smi` doit voir la carte.

**Proxmox (conteneur LXC)** :
- Intel : `rustnvr-lxc.sh --gpu --ai-gpu openvino` (transmet `/dev/dri` avec
  le groupe `render` et installe la version OpenVINO). Conteneur existant :
  transmettre `/dev/dri/renderD128` (Ressources → Ajouter → Passthrough de
  périphérique, GID du groupe `render` du conteneur), puis
  `rustnvr-update --gpu openvino` dans le conteneur.
- NVIDIA : le pilote est installé **sur l'hôte**, et la **même version** de
  sa partie utilisateur dans le conteneur
  (`./NVIDIA-Linux-x86_64-<version>.run --no-kernel-modules`), puis les
  périphériques transmis au conteneur, dans `/etc/pve/lxc/<ctid>.conf` :

  ```
  lxc.cgroup2.devices.allow: c 195:* rwm
  lxc.cgroup2.devices.allow: c 508:* rwm
  lxc.mount.entry: /dev/nvidia0 dev/nvidia0 none bind,optional,create=file
  lxc.mount.entry: /dev/nvidiactl dev/nvidiactl none bind,optional,create=file
  lxc.mount.entry: /dev/nvidia-uvm dev/nvidia-uvm none bind,optional,create=file
  lxc.mount.entry: /dev/nvidia-uvm-tools dev/nvidia-uvm-tools none bind,optional,create=file
  ```

  (le numéro de `nvidia-uvm`, ici 508, varie : `ls -l /dev/nvidia-uvm` sur
  l'hôte), puis `rustnvr-update --gpu cuda` dans le conteneur
  (`rustnvr-lxc.sh --ai-gpu cuda` le fait à la création ; le pilote et les
  périphériques restent à faire).

**Docker** : images `ghcr.io/guiyomee/rustnvr:latest-openvino` (avec le
pilote de calcul Intel) et `:latest-cuda` (amd64), au lieu de `:latest` (un
fork publie les siennes sous `ghcr.io/<compte>/<dépôt>`) :

```yaml
    image: ghcr.io/guiyomee/rustnvr:latest-openvino
    devices:
      - /dev/dri:/dev/dri
    group_add:
      - "992"            # groupe render de l'hôte : stat -c %g /dev/dri/renderD128
```

```yaml
    image: ghcr.io/guiyomee/rustnvr:latest-cuda
    gpus: all            # nvidia-container-toolkit sur l'hôte
```

(L'image `:latest` contient désormais aussi ONNX Runtime pour le processeur,
2 à 4 fois plus rapide que tract.)

**Home Assistant OS** : pas de carte NVIDIA possible (pas de runtime NVIDIA
pour les apps).

### Vérifié, et ce qui reste à vérifier

Vérifié sur une vraie puce graphique Intel, dans un conteneur LXC Proxmox
(28/11/2026). Vérifié aussi sans carte graphique : chaque version d'ONNX Runtime
téléchargée et réduite par `scripts/fetch-onnxruntime.sh`, chargée par
RustNVR ; OpenVINO sur son périphérique `CPU` donne exactement les mêmes
détections que le processeur (6 images) ; sans puce Intel (« Device GPU is
not available ») ou sans pilote NVIDIA (« libcuda.so.1: cannot open shared
object file », toutes les autres bibliothèques NVIDIA trouvées), le calcul
passe au processeur avec la raison ; `install.sh --gpu` installe, garde et
retire chaque version. ⚠ **CUDA pas encore essayé sur une vraie carte
NVIDIA** ; OpenVINO pas encore essayé dans Docker.

### Les analyses, une à la fois

Les images sont analysées **une à la fois**, sur un seul fil : quand
plusieurs caméras bougent ensemble, leurs images attendent leur tour. C'est ce
qui garde la mémoire au niveau du modèle (YOLOX-l : 474 Mio contre 617 Mio
avec trois analyses en parallèle ; YOLOX-s : 130 Mio). Si les analyses
prennent trop de retard (plus de 16 images en attente, message « picture
skipped » dans le journal), prenez un modèle plus léger, ou la carte
graphique. CodeProject.AI (fournisseur « CodeProject.AI / DeepStack ») reste
possible pour qui l'a déjà, mais n'est plus maintenu.

### Cartes graphiques vues par RustNVR

Paramètres → Intelligence artificielle → **Cartes graphiques** liste les
cartes que voit RustNVR, avec leur état :

| État | Signification | Que faire |
|---|---|---|
| Utilisable par RustNVR | le périphérique (`/dev/dri/renderD…`, `/dev/nvidia…`) est là et RustNVR peut l'ouvrir | rien |
| Non transmise au conteneur | la carte existe mais son périphérique n'est pas dans le conteneur | `devices: [/dev/dri:/dev/dri]` (Intel, AMD) ou `gpus: all` (NVIDIA, avec nvidia-container-toolkit) dans `compose.yaml` |
| Accès refusé | le périphérique est là mais le compte de RustNVR ne peut pas l'ouvrir | `group_add` avec le groupe propriétaire (`ls -n /dev/dri` sur l'hôte, souvent `render`) |
| Affichage seulement | carte virtuelle d'une VM, puce d'affichage d'un serveur : aucun calcul | transmettre la vraie carte à la VM (passthrough) |

Dans une machine virtuelle, RustNVR ne voit la carte de l'hôte que si elle a
été transmise à la VM ; sinon la liste ne montre que la carte virtuelle.

Avec CodeProject.AI, RustNVR affiche après chaque analyse **où elle a
tourné**, d'après le champ `inferenceDevice` de ses réponses.

La barre du haut affiche **GPU x %** quand une carte capable de calculer est
présente : l'occupation de **toute la carte**, tous programmes confondus
(la reconnaissance de RustNVR, FFmpeg, CodeProject.AI), sur les 2 dernières
secondes. Mesure : temps hors
veille (RC6) pour Intel, `gpu_busy_percent` pour AMD ; inconnue (« — ») pour
NVIDIA.

Vérifié : détection et mesures contre une arborescence `/sys` simulée (Intel
i915, AMD, NVIDIA, carte virtuelle QEMU), affichage dans Edge. ⚠ Pas encore
vérifié sur une vraie carte graphique.

## Limites

- Les filtres « Personne / Véhicule / Animal » s'appliquent dans le
  navigateur aux événements chargés (200 par défaut sur la période).
- Un objet immobile n'est jamais analysé : seule une détection de mouvement
  déclenche l'analyse (au plus `max_pictures` images par événement).
- Coût et précision non mesurés avec un vrai modèle.

## Ajouter un fournisseur

Un fournisseur implémente le trait `ObjectDetector` de la crate
`rustnvr-ai` : il reçoit une image JPEG et rend des `DetectedObject`
(étiquette, confiance, cadre en fractions de l'image). Les filtres, le délai
maximal et l'enregistrement sont communs (`Analyzer`). Un fournisseur dans le
processus (ONNX Runtime) devra rester optionnel à la compilation pour ne pas
alourdir le binaire par défaut.
