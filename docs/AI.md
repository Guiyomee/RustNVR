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

Sur une puce graphique Intel : voir « Carte graphique (GPU) »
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
3. **Par caméra** (page de la caméra, onglet Réglages → Objets à reconnaître) : cochez les objets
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
- **Regarder de plus près** (`zoom`, activé par défaut, *depuis la
  2026.12.02*) : le modèle réduit l'image à sa taille d'entrée (416 ou
  640 px selon le modèle) ; un chat de 70 px sur une image de 2304 px n'y
  fait plus qu'une douzaine de pixels et n'est souvent pas vu. La détection
  de mouvement donne la zone qui bouge : sur l'image analysée (320×180),
  les cellules de 8×8 px qui ont au moins 3 pixels changés, regroupées
  entre voisines, le plus gros groupe étant gardé ; les pixels isolés
  (bruit, compression, feuilles) et les groupes tenus dans les 8 % du haut
  ou du bas (l'horloge de la caméra) sont laissés de côté. Quand aucun
  objet reconnu sur l'image entière ne recouvre cette zone et qu'elle est
  petite, un carré de 416 px au moins, deux fois plus grand que
  cette zone, est découpé dans le flux principal (masques de
  confidentialité appliqués avant) et analysé à son tour (640 px au plus).
  Rien de plus quand le mouvement est grand (le carré dépasserait l'image)
  ou quand le gain serait inférieur à 1,5. Les cadres trouvés sont
  replacés en fractions de l'image entière, puis filtrés par zones et
  objets comme les autres, et ajoutés à ceux de l'image entière. Coût : une
  analyse de plus par image où ce qui bouge est petit et n'est pas
  expliqué. Image gardée avec
  `keep_pictures` : le carré lui-même.
  Limites, vues sur la vidéo de gogui63 (13/12) : le zoom ne regarde que
  là où la détection voit du mouvement. Un chat assis qui tourne la tête
  ne déclenche pas la détection (quelques pixels sur 320×180, même à la
  sensibilité 95) ; une caméra qui tourne fait bouger toute l'image (pas de
  zoom) ; et dès qu'un objet est reconnu (une voiture garée), l'IA cesse
  d'analyser les images suivantes de l'événement.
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

## Reconnaissance de visages *(expérimental, #47)*

But : distinguer **connu / inconnu** pour des automatisations (membre de la
famille vs inconnu à la porte). Conception complète : CONCEPTION_VISAGES.md
(interne).

**Enrôler.** La page **« Visages »** (administrateurs) parcourt les images
**déjà conservées** par la reconnaissance d'objets (`.captures/`, voir
« Rejouer l'IA ») sur une période choisie, détecte les visages, calcule leur
empreinte, **regroupe** les visages qui se ressemblent et les présente pour
qu'on les nomme et les **enregistre** comme personnes (noms + empreintes en
base, vignettes sous `.faces/`). On peut voir et retirer les visages d'une
personne, la renommer, la supprimer.

**Reconnaître en direct** *(après la 2027.01.01, à activer dans Paramètres →
Intelligence artificielle, une fois les modèles téléchargés et au moins une
personne enregistrée).* Quand la reconnaissance d'objets trouve une **personne**
sur l'image d'un événement, RustNVR cherche les visages, les compare aux
personnes enrôlées (au plus proche, sur plusieurs images de l'événement) et
**étiquette l'événement** avec le nom reconnu (badge sur la carte de
l'événement, filtre « personne » sur la page Événements). Sur un événement, un
bouton permet d'**effacer** ou de **réattribuer** le nom. L'enregistrement
vidéo n'en dépend jamais.

**Notifier.** À la fin d'un événement, l'identité part vers **MQTT / Home
Assistant** (un capteur par personne + « Visage inconnu », voir docs/MQTT.md) et
vers un **webhook « Visage reconnu »** (Paramètres → Webhooks), pour les
automatisations « si Julie rentre… » / « un inconnu à la porte ». Les personnes
enrôlées sont incluses dans la **sauvegarde chiffrée** (biométrique protégé).

**Deux modèles, sur le processeur**, téléchargés une fois comme YOLOX
(Paramètres → Intelligence artificielle), jamais embarqués :

| Rôle | Modèle | Licence | Taille |
|---|---|---|---|
| Détection du visage | **YuNet** (`face_detector`) | BSD-3-Clause (YuNet / libfacedetection) | ≈ 227 Ko |
| Empreinte (vecteur 128-d) | **SFace** (`face_recognizer`) | Apache-2.0 (OpenCV Zoo) | ≈ 37 Mo |

Les `.onnx` viennent de l'**OpenCV Zoo** (miroir Hugging Face `opencv/…`, URL
figée sur un commit, vérifiée par SHA-256). Détection puis empreinte tournent
sur le CPU (≈ 22 ms + ≈ 6 ms par visage sur un cœur) ; la comparaison est une
distance cosinus (seuil 0,363), le regroupement un algorithme glouton par
similarité, sans dépendance.

**Transparence (donnée biométrique).** Une empreinte de visage est une donnée
biométrique : la fonction est **désactivée par défaut** (tant que les modèles
ne sont pas téléchargés) et rien ne sort du serveur. Le jeu d'entraînement de
**SFace** contient **MS-Celeb-1M** (jeu d'images retiré depuis, collecté sans
consentement) : comme tout l'écosystème du domaine (Frigate, DeepFace, immich,
CompreFace…). RustNVR **ne télécharge que les poids** du modèle et **ne
redistribue aucun jeu de données** — exactement comme pour les modèles d'objets.
YuNet, lui, est entraîné sur WIDER Face. C'est un choix pragmatique assumé,
faute d'ONNX prêt à l'emploi sur un jeu « propre » (voir CONCEPTION_VISAGES.md
§ 5.1).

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
Le seuil de confiance appliqué est celui de l'image : jour ou nuit selon son
heure et, avec « la vision de nuit de la caméra », l'état noté avec l'image
(les images gardées avant la 2026.12.01 suivent les heures de nuit).
Avec « Lire les plaques », la plaque de chaque véhicule trouvé est lue aussi
(« Voiture 64 % (AB123CD) ») ; sur l'image gardée elle-même, celle du flux
secondaire, donc moins souvent qu'en direct, qui lit les plaques sur une image
du flux principal.

Vérifié sur une instance de test : images gardées pendant un vrai événement
(mire GStreamer, deux images, rien trouvé), rejeu avec YOLOX-nano (photo d'un
parking : « rien » devient quatre voitures), noms de fichiers piégés refusés.

## Carte graphique (GPU)

La reconnaissance intégrée calcule sur le processeur, ou **sur la puce
graphique d'un processeur Intel** (6e génération et plus : mini-PC, NUC,
i3/i5/i7 avec puce intégrée, N100, Arc, Core Ultra) grâce à **OpenVINO**,
le moteur d'Intel. Réglage « Calcul » de Paramètres → Intelligence
artificielle : **Automatique** (défaut, `device = "auto"` du fournisseur
`onnx`) prend la puce dès qu'OpenVINO est téléchargé et qu'elle répond, le
processeur sinon ; **Processeur seulement** (`device = "cpu"`) laisse la puce
aux conversions vidéo. Les versions d'OpenVINO et du pilote sont notées à
côté des fichiers : quand une nouvelle version de RustNVR en fixe de plus
récentes, l'interface propose « Mettre à jour » (les anciennes servent en
attendant).

Mesuré le 28/11 dans le LXC de production (i5-6500, puce HD 530, Debian 13,
RustNVR enregistrant en même temps), sur les dix images de référence :

| Modèle | Puce Intel (OpenVINO) | Processeur (ONNX Runtime 1.32) |
|---|---|---|
| YOLOX-s | **84 ms** | 198 ms |
| YOLOX-m | **180 ms** | 446 ms |

Mêmes objets trouvés (scores à ±0,02 : la puce calcule en demi-précision). Le
premier chargement d'un modèle sur la puce dure environ 5 s (compilation pour
la puce) ; OpenVINO en garde le résultat dans `<data_dir>/openvino/cache`
(≈ 100 Mo pour YOLOX-m) et les démarrages suivants prennent 0,3 à 0,5 s.

Rien n'est livré avec RustNVR ; le bouton « Télécharger » du réglage prend :

- **OpenVINO** : le paquet officiel `onnxruntime-openvino` 1.24.1 d'Intel et
  Microsoft sur PyPI (85 Mo, ≈ 150 Mo installé dans `<data_dir>/openvino`),
  qui remplace pour tout le programme l'ONNX Runtime 1.32 des archives ;
- **le pilote de calcul d'Intel** (OpenCL), seulement si la machine n'en a
  pas (pas de `/etc/OpenCL/vendors/intel*.icd`) : Debian 13 ne l'a plus, et
  un conteneur ne peut pas l'installer. Ce sont les paquets officiels
  d'Intel sur GitHub, dans `<data_dir>/intel-gpu-driver`, rien n'est
  installé dans le système. Intel publie deux branches pour des puces
  différentes ; l'identifiant PCI de la puce choisit la bonne :
  - `legacy1` 24.35 (6e à 11e génération ; HD 5xx/6xx, UHD 6xx, Iris Plus) :
    152 Mo ;
  - actuelle 26.44 (12e génération et plus) : 112 Mo, demande glibc 2.38
    (Debian 13, Ubuntu 24.04, l'image Docker) : sur Debian 12, installez
    plutôt `intel-opencl-icd` de Debian.

Versions et empreintes SHA-256 fixées dans le code
(`crates/rustnvr-ai/src/openvino.rs`, `intel_driver.rs`), comme les modèles.
Un programme ne trouve des bibliothèques que par l'environnement avec lequel
il démarre : avec le pilote téléchargé, RustNVR **se relance lui-même une
fois** au démarrage (`OCL_ICD_VENDORS`, `LD_LIBRARY_PATH` ; même numéro de
processus, rien à faire pour systemd ou Docker). Un changement de calcul
prend donc effet au prochain démarrage, ce que l'interface signale.

Il faut aussi :

- que RustNVR **voie la puce** : `/dev/dri` dans le conteneur (`devices`,
  `group_add` du groupe `render`) ou dans le LXC (`dev0:
  /dev/dri/renderD128,gid=<render>`), comme pour la conversion vidéo ;
  installé par l'archive, le service systemd doit avoir
  `PrivateDevices=no` (`rustnvr.service.d/devices.conf`, posé par
  `install.sh` quand la puce est là, revu à chaque mise à jour) ;
- le chargeur OpenCL `libOpenCL.so.1` (paquet `ocl-icd-libopencl1`, déjà
  là avec FFmpeg ; dans l'image Docker et le script Proxmox).

**La puce perdue en route** (rendue à une VM, pilote planté) : après
3 analyses de suite en échec sur la puce, le modèle est rechargé sur le
processeur (même bibliothèque, quelques centaines de ms) et l'image refaite ;
la puce est réessayée 10 min plus tard, puis toutes les 10 min, et reprend
le modèle dès qu'elle répond. « Calcul » affiche où il tourne à ce moment-là.
Vérifié par un test de la décision (`ChipWatch`) ; ⚠ pas encore en retirant
vraiment la puce.

L'interface dit ce qui manque (puce invisible, accès refusé, puce inconnue,
chargeur absent). Dans tous les cas où la puce ne répond pas, **le calcul
reste sur le processeur** et un avertissement l'explique dans le journal.
Vérifié sur la HD 530 (branche `legacy1`) ; ⚠ la branche actuelle (12e
génération et plus) n'est pas encore testée sur une vraie puce.

### Sur une carte NVIDIA (CUDA) *(depuis la 2026.12.01, en test)*

D'après la PR #22 de cddu33 sur GitHub, reprise en téléchargement à la
demande comme OpenVINO. En **Automatique**, une carte NVIDIA passe avant la
puce Intel (comme Frigate) dès que **CUDA** est téléchargé : bouton
« Télécharger CUDA » du réglage « Calcul », proposé quand RustNVR voit une
carte. Il prend sur PyPI, comme un `pip install`, la version GPU d'ONNX
Runtime 1.32.0 de Microsoft et les bibliothèques NVIDIA qu'elle demande
(CUDA 13 : runtime, cuBLAS, cuFFT, cuRAND, NVRTC ; cuDNN 9), chacune
vérifiée par son empreinte SHA-256 (`crates/rustnvr-ai/src/cuda.rs`) :
**≈ 1,5 Go téléchargés, 2,2 Go installés** dans `<data_dir>/cuda`, avec
leurs licences. Rien de NVIDIA n'est livré dans l'archive ni dans l'image
Docker : c'est la machine de l'utilisateur qui télécharge. Comme pour
OpenVINO, la bibliothèque remplace celle du processeur pour tout le
programme : le changement prend effet au **prochain démarrage**.

Il faut :

- une carte **Turing ou plus récente** (GTX 16xx, RTX 20xx et suivantes :
  CUDA 13 ne prend plus les Maxwell, Pascal, Volta) et son pilote **580 ou
  plus récent** sur la machine : `libcuda.so.1` n'est jamais téléchargé ;
- **Debian** : le paquet `nvidia-driver` (ou celui de NVIDIA) ; `nvidia-smi`
  doit voir la carte, et le service systemd doit voir `/dev/nvidia*`
  (`PrivateDevices=no`, comme pour la puce Intel) ;
- **Docker** : le NVIDIA Container Toolkit sur l'hôte et `gpus: all` dans
  `compose.yaml` (lignes en commentaire) : il apporte `libcuda.so.1` et les
  périphériques ;
- **LXC Proxmox** : le pilote **sur l'hôte**, la **même version** de sa
  partie utilisateur dans le conteneur
  (`./NVIDIA-Linux-x86_64-<version>.run --no-kernel-modules`), et les
  périphériques transmis dans `/etc/pve/lxc/<ctid>.conf` :

  ```
  lxc.cgroup2.devices.allow: c 195:* rwm
  lxc.cgroup2.devices.allow: c 508:* rwm
  lxc.mount.entry: /dev/nvidia0 dev/nvidia0 none bind,optional,create=file
  lxc.mount.entry: /dev/nvidiactl dev/nvidiactl none bind,optional,create=file
  lxc.mount.entry: /dev/nvidia-uvm dev/nvidia-uvm none bind,optional,create=file
  lxc.mount.entry: /dev/nvidia-uvm-tools dev/nvidia-uvm-tools none bind,optional,create=file
  ```

  (le numéro de `nvidia-uvm`, ici 508, varie : `ls -l /dev/nvidia-uvm` sur
  l'hôte).

L'interface dit ce qui manque (aucune carte, périphériques non transmis,
pilote `libcuda.so.1` absent) ; tant que la carte n'est pas prête, le calcul
reste sur la puce Intel ou le processeur, et le journal dit une fois
« CUDA is downloaded but not used » avec la raison. Si la carte ne prend
pas le modèle, il tourne sur le processeur avec la même bibliothèque.
Vérifié sur la VM de développement, **sans carte NVIDIA** : les sept paquets
téléchargés et vérifiés (26 s), les bibliothèques gardées, ONNX Runtime GPU
chargé et le modèle sur le processeur faute de carte. ⚠ **Pas encore essayé
sur une vraie carte** : c'est le travail des testeurs.

### Les analyses, une à la fois

Les images sont analysées **une à la fois**, sur un seul fil : quand
plusieurs caméras bougent ensemble, leurs images attendent leur tour. C'est ce
qui garde la mémoire au niveau du modèle (YOLOX-l : 474 Mio contre 617 Mio
avec trois analyses en parallèle ; YOLOX-s : 130 Mio). Si les analyses
prennent trop de retard (plus de 16 images en attente, message « picture
skipped » dans le journal), prenez un modèle plus léger.
CodeProject.AI (fournisseur « CodeProject.AI / DeepStack ») peut aussi
calculer sur une carte, avec son image `cuda` et le réglage de son module de
détection. ⚠ CodeProject.AI n'est plus mis à jour depuis décembre 2024
(DeepStack depuis 2022) : il reste pris en charge, mais pour une carte
NVIDIA, CUDA ci-dessus, pour une puce Intel, OpenVINO, et pour un Coral, le
fournisseur `edgetpu` plus haut sont les bons choix.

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

Le bouton « Carte NVIDIA : passer par CodeProject.AI » choisit ce fournisseur ;
après chaque analyse, RustNVR affiche **où elle a tourné** (« Calcul : GPU »),
d'après le champ `inferenceDevice` des réponses de CodeProject.AI.

La barre du haut affiche **GPU x %** quand une carte capable de calculer est
présente : l'occupation de **toute la carte**, tous programmes confondus
(la reconnaissance de RustNVR, FFmpeg, CodeProject.AI), sur les 2 dernières
secondes. Mesure : temps hors
veille (RC6) pour Intel, `gpu_busy_percent` pour AMD ; inconnue (« — ») pour
NVIDIA.

Vérifié : détection et mesures contre une arborescence `/sys` simulée (Intel
i915, AMD, NVIDIA, carte virtuelle QEMU), affichage dans Edge. ⚠ Pas encore
vérifié sur une vraie carte graphique.

## Modèle de vision : une phrase par événement et un second avis *(après la 2026.12.02, en test)*

En plus de la reconnaissance d'objets, RustNVR peut envoyer **la meilleure
image d'un événement** (la première où un objet voulu est reconnu) à un
modèle de langage qui voit les images (VLM). Il en revient :

- **une phrase** qui décrit l'événement, dans la langue de RustNVR
  (« Un livreur dépose un colis devant la porte ») : gardée avec
  l'événement (`description`), publiée sur MQTT et envoyée aux webhooks
  (voir [MQTT.md](MQTT.md)) ;
- **un second avis sur les personnes** (option par caméra) : une personne
  reconnue par l'IA que le modèle ne voit pas est écartée, l'événement
  n'est pas annoncé pour elle. Le capteur « Personne » attend alors la
  réponse (1 à quelques secondes selon le service).

Coupé par défaut ; réglage dans Paramètres → Intelligence artificielle →
Modèle de vision, ou dans `config.toml`. Trois sortes de services, au choix
de chacun :

| `provider` | Services | Clé |
|---|---|---|
| `ollama` | [Ollama](https://ollama.com), sur le réseau local (`http://<machine>:11434`) ; modèles qui voient les images : `qwen2.5vl`, `gemma3`, `llava`, `llama3.2-vision`… | non |
| `openai` | Tout service à l'API « chat completions » d'OpenAI : OpenAI, Mistral (`url = "https://api.mistral.ai/v1"`, modèles `pixtral` ou `mistral-small`), OpenRouter, LM Studio, vLLM, LocalAI | selon le service |
| `anthropic` | Claude, par le SDK Rust officiel d'Anthropic (`claude-opus-5-5`, `claude-haiku-5-5`…) | oui |

```toml
[ai.vision]
provider = "ollama"
url = "http://192.168.1.50:11434"
model = "qwen2.5vl:7b"
# api_key_env = "VISION_API_KEY"   # services payants : clé dans l'environnement
# timeout_seconds = 30
# max_per_hour = 60                 # toutes caméras ensemble ; 0 : sans limite
# keep_alive_minutes = 30           # Ollama : garder le modèle chargé (0 : 5 min)
# prompt = "Une phrase : qui est là, ce qu'il fait, la couleur de ses vêtements."
```

Puis, par caméra (Réglages → Objets, ou `PUT /cameras/{id}/motion`) :
`vision = true`, `vision_objects = ["person"]` (vide : tout objet reconnu),
`vision_check = true` pour le second avis. La reconnaissance d'objets doit
être active : c'est elle qui choisit l'image. Un bouton (ou
`POST /api/v1/events/{id}/describe`, l'outil MCP `describe_event`) décrit
aussi un événement à la demande.

**Vie privée et coût.** Avec un service en ligne (OpenAI, Mistral, Claude),
les images partent chez lui : n'activez la vision que sur les caméras
voulues (pas celles de l'intérieur). Chaque image est facturée : environ
1 000 jetons d'entrée pour une image de 1024×768 ; avec Claude, environ
0,5 centime par image pour Claude Opus 5.5 et 0,01 centime pour Claude
Haiku 5.5 (estimations, pas des mesures). `max_per_hour` borne la
dépense. Ollama est gratuit et reste chez vous, mais demande une carte
graphique pour répondre vite (1 à 3 s ; 10 à 60 s sur le processeur).

**Le modèle choisi dans une liste.** « Charger la liste » demande au
service ses modèles (`POST /api/v1/ai/vision/models`) ; pour Ollama, la
liste est lue tout de suite et ne garde que les modèles qui voient les
images. « Un autre modèle » permet d'en saisir un absent de la liste.

**Ce que dit la phrase.** La question envoyée demande de ne décrire que
ce qui se voit, sans deviner d'intention : le 20/12, avant cette règle,
quelqu'un qui passait devant la sonnette avait été décrit comme « en train
de se cacher derrière un buisson ».

**Ollama : modèle chargé.** Le premier chargement de `qwen2.5vl:7b` sur une
RTX 2080 Ti a pris 40 à 60 s, puis 6 s par image une fois chargé (mesures
du 20/12, appel complet depuis RustNVR). Ollama le décharge après
5 minutes sans demande : RustNVR lui demande de le garder
`keep_alive_minutes` (30 par défaut), au prix de 6 Go de mémoire graphique
occupés pendant ce temps.

**Webhook « Description ».** Un webhook peut recevoir la phrase avec
l'image envoyée au modèle (Paramètres → Webhooks, case « Description
(modèle de vision) ») : utile pour une notification qui dit ce qui se
passe, avec la photo que le modèle a vue.

**Sûreté.** Une panne, un délai dépassé ou la limite horaire ne bloquent
jamais l'événement : il continue sans description, et la personne reste
(le second avis ne fait qu'écarter). La clé d'API n'est jamais renvoyée par
l'API ni écrite dans les journaux ; elle ne suit jamais une nouvelle adresse
(changer l'adresse demande de la saisir à nouveau), et l'outil MCP
`set_ai_settings` ne peut pas changer le modèle de vision. La description
est un texte écrit par un modèle d'après une image : elle est affichée comme
du texte, jamais interprétée.

Avec Claude, RustNVR demande une réponse au format imposé et un effort
faible (modèles récents), et laisse un autre modèle répondre si le premier
refuse (`fallbacks`, Claude Opus 5.5, Sonnet 5.5, Fable). Essayé le 20/12
avec Ollama (`qwen2.5vl:7b`, RTX 2080 Ti) ; Claude, OpenAI et Mistral pas
encore.

## Serveur MCP : RustNVR dans un assistant IA

Rien à voir avec la reconnaissance d'objets : le **serveur MCP** (Model
Context Protocol) permet à un assistant IA — Claude Desktop, Claude Code,
Home Assistant, n8n, l'inspecteur MCP — de consulter et piloter RustNVR.
Désactivé par défaut ; il faut des comptes (donc la base de données).

**Activer** : Paramètres → Intelligence artificielle → onglet **MCP**,
interrupteur, puis le **niveau maximal** :

| Niveau | L'assistant peut |
|---|---|
| Lecture | lister les caméras, événements, enregistrements, signets, protections, time-lapses ; voir une capture ou la vignette d'un événement ; l'état du système et du stockage |
| Action | en plus : mettre en pause la détection ou une caméra, aller à une position PTZ, ajouter un signet, protéger une période, exporter un extrait (lien de téléchargement), lancer un time-lapse, créer un événement manuel |
| Administration | en plus : lire les journaux, régler la détection d'une caméra et l'IA, redémarrer une caméra, supprimer des événements (aperçu d'abord, puis confirmation) |

Un assistant n'a jamais plus que le compte de son jeton : un lecteur ou un
jeton en lecture seule reste en lecture, et ne voit que ses caméras. Chaque
outil peut aussi être désactivé un par un. Comptes, mots de passe, jetons,
sauvegardes, mises à jour, arrêt, ajout ou suppression de caméras et de
stockages, et secrets ne sont **jamais** proposés. Les plaques
d'immatriculation et le nom des personnes reconnues ne sont donnés qu'au
niveau Administration. Les actions
sont notées au journal d'activité (`mcp:<outil>`) et listées dans l'onglet.

**Se connecter** : créez un jeton d'API (Paramètres → Utilisateurs → Jetons ;
lecture seule conseillée), puis :

```sh
# Claude Code
claude mcp add --transport http rustnvr https://nvr.local:8080/api/v1/mcp \
  --header "Authorization: Bearer rnvr_…"
```

Claude Desktop (et tout client qui ne parle que stdio) passe par la commande
`rustnvr mcp`, qui relaie vers le serveur ; le jeton est lu dans une variable
d'environnement, jamais en argument :

```json
{ "mcpServers": { "rustnvr": {
    "command": "rustnvr",
    "args": ["mcp", "--url", "https://nvr.local:8080"],
    "env": { "RUSTNVR_TOKEN": "rnvr_…" } } } }
```

Cette forme suppose RustNVR installé sur le poste de Claude Desktop. Le plus
souvent RustNVR tourne sur un serveur Linux et Claude sous Windows ou Mac :
le pont se lance alors sur le serveur par SSH (client OpenSSH, intégré à
Windows 10 et macOS, avec une clé SSH). Le jeton reste dans un fichier du
serveur (`~/.rustnvr-token`, `chmod 600`), ni dans la configuration ni sur
une ligne de commande ; sur la boucle locale, `--insecure` ne fait rien
courir de risque. Avec Docker, lancer la commande dans le conteneur
(`docker exec -i`).

```json
{ "mcpServers": { "rustnvr": {
    "command": "ssh",
    "args": ["utilisateur@nvr.local",
      "RUSTNVR_TOKEN=$(cat ~/.rustnvr-token) rustnvr mcp --url https://127.0.0.1:8080 --insecure"] } } }
```

L'onglet MCP donne ces deux configurations, remplies avec l'adresse de la
page. Certificat auto-signé : `--ca-file <certificat.pem>` (ou `--insecure`
sur un réseau de confiance). En `http://` vers une autre machine, le jeton
circule en clair : `rustnvr mcp` le signale. Tester avec l'inspecteur : `npx @modelcontextprotocol/inspector`,
transport « Streamable HTTP », adresse `…/api/v1/mcp`, en-tête
`Authorization: Bearer rnvr_…`.

**Limites** : pas d'OAuth, donc pas de connecteur distant claude.ai ; prévu
pour le réseau local ou un VPN, jamais ouvert sur Internet. Les captures sont
réduites à « Taille des images » (1280 px par défaut), deux à la fois. Les
vidéos ne passent jamais par MCP : `export_clip` renvoie un lien qui demande
le jeton. `list_cameras` et `get_camera` ne donnent jamais l'adresse, les
URL ni l'utilisateur d'une caméra. `update_camera_motion` demande
`confirm: true` pour toucher aux masques de confidentialité, couper les
notifications, activer la suppression des événements et vidéos sans objet
reconnu ou envoyer des images au modèle de vision ; `set_ai_settings` le
demande pour activer la reconnaissance de visages. **Prudence au niveau Administration** : les noms de caméras, de
zones et de lignes et les lignes du journal arrivent à l'assistant ; qui
peut les écrire pourrait y glisser des consignes. Ne connectez qu'un
assistant de confiance et relisez ce qu'il propose avant de confirmer.
Détails du protocole : API_CONTRACT.md et
[ADR 0002](adr/0002-mcp.md).

## Limites

- Les filtres « Personne / Véhicule / Animal » s'appliquent dans le
  navigateur aux événements chargés (200 par défaut sur la période).
- Un objet immobile n'est jamais analysé : seule une détection de mouvement
  déclenche l'analyse (au plus `max_pictures` images par événement).
- Coût et précision non mesurés avec un vrai modèle.
- Modèle de vision : une seule image par événement ; essayé avec Ollama
  seulement.

## Ajouter un fournisseur

Un fournisseur implémente le trait `ObjectDetector` de la crate
`rustnvr-ai` : il reçoit une image JPEG et rend des `DetectedObject`
(étiquette, confiance, cadre en fractions de l'image). Les filtres, le délai
maximal et l'enregistrement sont communs (`Analyzer`). Un fournisseur dans le
processus (ONNX Runtime) devra rester optionnel à la compilation pour ne pas
alourdir le binaire par défaut.
