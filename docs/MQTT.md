# MQTT et Home Assistant

RustNVR publie l'état des caméras, les mouvements détectés et leurs images sur
un broker MQTT, et annonce ses entités à Home Assistant (découverte MQTT).
Vérifié avec Mosquitto 2 et avec une installation
Home Assistant réelle : toutes les entités ci-dessous sont découvertes.

## Mise en route avec Home Assistant

1. Dans Home Assistant : installez le module complémentaire « Mosquitto
   broker » et l'intégration « MQTT », puis créez un utilisateur Home
   Assistant dédié (par exemple `rustnvr`) ; le broker accepte les comptes
   Home Assistant.
2. Dans RustNVR : **Paramètres → MQTT / Home Assistant**, cochez « Se
   connecter », saisissez l'adresse de Home Assistant, le port `1883`,
   l'utilisateur et le mot de passe, puis « Enregistrer et se connecter ».
   L'état passe à « Connecté ».
3. Dans Home Assistant : chaque caméra apparaît comme un appareil
   (Paramètres → Appareils → MQTT), relié à l'appareil « RustNVR ».

Les réglages saisis dans l'interface sont écrits dans `mqtt.ui.toml`, à côté de
`config.toml` (lisible par son seul propriétaire : il contient le mot de
passe). On peut aussi utiliser la section `[mqtt]` de `config.toml` (voir
`config.example.toml`), avec `password_env` pour garder le mot de passe hors
du fichier.

## Entités Home Assistant

Par caméra (appareil nommé comme la caméra) :

| Entité | Type | Rôle |
|---|---|---|
| Mouvement | `binary_sensor` (`motion`) | événement de mouvement en cours |
| Connexion | `binary_sensor` (`connectivity`, diagnostic) | flux principal reçu |
| Enregistrement continu | `binary_sensor` | enregistrement activé (continu ou sur mouvement) |
| Mode d'enregistrement | `select` (configuration) | « Continu », « Sur mouvement » ou « Arrêté » ; la caméra redémarre (quelques secondes sans image) ; caméras de l'interface seulement (celles de `config.toml` ne changent pas, un avertissement est journalisé) |
| Détection de mouvement | `switch` (configuration) | active ou coupe la détection de la caméra |
| Enregistrement du son | `switch` (configuration) | enregistre ou non le son de la caméra (caméras de l'interface) |
| Vision nocturne | `binary_sensor` | la caméra filme en vision nocturne (image en noir et blanc, infrarouge), mesuré chaque minute sur l'image ; publié une fois connu |
| Redémarrer la caméra | `button` (configuration) | redémarre la caméra par ONVIF ; seulement pour les caméras dont le port ONVIF est réglé (compte administrateur de la caméra nécessaire) |
| Caméra active | `switch` | coupé : la caméra est mise en pause (ni connexion, ni enregistrement, ni détection) jusqu'à ce qu'on le rallume ou jusqu'au redémarrage de RustNVR, qui ne garde pas la pause ; toutes les caméras, celles de `config.toml` comprises |
| Notifications | `switch` | coupé : plus de notification (webhooks) des mouvements, objets et passages de la caméra ; elle enregistre et garde ses événements, ses entités MQTT continuent, les pannes sont toujours signalées. Gardé au redémarrage (réglages de détection de la caméra) |
| Personne | `binary_sensor` (`occupancy`) | personne reconnue pendant le mouvement (seulement avec l'IA optionnelle, [AI.md](AI.md)) |
| Véhicule | `binary_sensor` (`occupancy`) | voiture, camion, bus, moto, vélo, bateau, train ou avion reconnu pendant le mouvement (seulement avec l'IA optionnelle) |
| Animal | `binary_sensor` (`occupancy`) | chien, chat, oiseau, cheval, mouton, vache, ours, éléphant, zèbre ou girafe reconnu pendant le mouvement (seulement avec l'IA optionnelle) |
| Personnes | `sensor` (`measurement`) | nombre de personnes sur la dernière image analysée du mouvement en cours, 0 à sa fin (seulement avec l'IA optionnelle) |
| Clip en cours | `binary_sensor` | le clip vidéo d'un événement terminé de la caméra est en préparation (seulement avec les clips des événements, Paramètres → MQTT) |
| Dernier clip | `sensor` | heure de fin de l'événement du dernier clip (`device_class: timestamp`) ; attributs : `clip_url` (adresse du MP4), `id`, `start_ms`, `end_ms`, `objects`, `bytes` (seulement avec les clips des événements) |
| Dernier time-lapse | `sensor` | période de la dernière vidéo de time-lapse prête (`2026-12-08`, `2026-W50`…) ; attributs : `rule`, `rule_name`, `path`, `url`, `bytes` (depuis la 2026.12.02) |
| Dernier mouvement | `camera` | image prise au début du dernier événement |
| Dernière personne | `camera` | image où une personne a été reconnue, cadres bleus dessinés (seulement avec l'IA optionnelle) |
| Créer un événement | `button` | événement « manuel » de 30 s : vignette, analyse par l'IA optionnelle, webhooks, page Événements ; une caméra « sur mouvement » enregistre pendant ce temps (plus les secondes d'avant et d'après) ; n'allume pas le capteur « Mouvement » |
| Prendre une capture | `button` | image de la caméra tout de suite (flux principal, 1920 px de large au plus, masques de confidentialité appliqués), publiée sur l'entité « Capture » |
| Capture | `camera` | dernière image prise par le bouton « Prendre une capture » |
| Position PTZ | `select` | caméras motorisées (port ONVIF réglé) : choisir une position enregistrée y envoie la caméra ; les options sont les noms des positions, lus au démarrage et après chaque ajout ou suppression depuis l'interface (une position créée dans l'appli du fabricant apparaît au prochain démarrage) |
| PTZ gauche, PTZ droite, PTZ haut, PTZ bas, PTZ zoom avant, PTZ zoom arrière | `button` | caméras motorisées (elles ont répondu en ONVIF PTZ) : chaque appui fait bouger la caméra un court instant (0,6 s à mi-vitesse) |

Pour une caméra dont le port ONVIF est réglé, l'appareil Home Assistant
porte ce que la caméra dit d'elle-même (fabricant, modèle, firmware, numéro
de série), lu au démarrage ; sinon « RustNVR / Caméra ».

Pour RustNVR (appareil « RustNVR ») : « Caméras en ligne », « Espace disque
faible » (problème) et « Disque des
enregistrements » (% utilisé du disque local), mis à jour toutes les minutes ;
et l'interrupteur « Détection (toutes les caméras) » : coupé, la détection de
mouvement est en pause sur toutes les caméras (mode « présent » d'une
automatisation), sans toucher aux réglages de chacune ; rétabli, chaque caméra
reprend avec ses réglages. La pause survit au redémarrage de RustNVR ;
l'interface l'affiche dans un bandeau avec un bouton « Reprendre ». Pendant la
pause : pas d'événements de mouvement ni de passages de ligne, et les caméras
« sur mouvement » n'enregistrent rien (sauf événement manuel).

Toutes les entités deviennent « indisponibles » quand RustNVR s'arrête ou perd
la connexion (message `offline` de dernière volonté). Les identifiants uniques
sont `<client_id>_<caméra>_<entité>` : ils restent stables d'un redémarrage à
l'autre, et deux RustNVR peuvent partager un broker avec des `client_id`
différents. Une caméra supprimée est retirée de Home Assistant (messages
retenus vides).

## Topics

`<p>` est le préfixe des topics (`rustnvr` par défaut).

| Topic | Contenu | Retenu |
|---|---|---|
| `<p>/availability` | `online` / `offline` | oui |
| `<p>/<caméra>/status` | `online` / `offline` | oui |
| `<p>/<caméra>/motion` | `ON` / `OFF` | oui |
| `<p>/<caméra>/motion_detection` | `ON` / `OFF` (détection activée) | oui |
| `<p>/<caméra>/motion_detection/set` | commande `ON` / `OFF` | — |
| `<p>/<caméra>/audio` | `ON` / `OFF` (son enregistré) | oui |
| `<p>/<caméra>/audio/set` | commande `ON` / `OFF` | — |
| `<p>/<caméra>/night` | `ON` / `OFF` (vision nocturne), publié une fois connu | oui |
| `<p>/<caméra>/reboot` | n'importe quel message (commande) : redémarre la caméra par ONVIF | — |
| `<p>/<caméra>/active` | `ON` / `OFF` (caméra en marche, pas en pause) | oui |
| `<p>/<caméra>/active/set` | commande `ON` (reprendre) / `OFF` (pause jusqu'au redémarrage) | — |
| `<p>/<caméra>/notifications` | `ON` / `OFF` (notifications de ses détections envoyées) | oui |
| `<p>/<caméra>/notifications/set` | commande `ON` / `OFF` | — |
| `<p>/<caméra>/person` | `ON` / `OFF` (personne reconnue, IA optionnelle) | oui |
| `<p>/<caméra>/vehicle` | `ON` / `OFF` (véhicule reconnu, IA optionnelle ; mêmes règles que `person`) | oui |
| `<p>/<caméra>/animal` | `ON` / `OFF` (animal reconnu, IA optionnelle ; mêmes règles que `person`) | oui |
| `<p>/<caméra>/clip_pending` | `ON` / `OFF` (un clip d'événement est en préparation, clips des événements) | oui |
| `<p>/<caméra>/clip` | JSON du dernier clip prêt : `id` (événement), `camera`, `start_ms`, `end_ms`, `objects` (étiquettes reconnues), `clip_url`, `bytes` | oui |
| `<p>/<caméra>/timelapse` | JSON de la dernière vidéo de time-lapse prête (depuis la 2026.12.02) : `camera`, `rule` (vide pour le time-lapse quotidien, `demande` pour « À la demande »), `rule_name` (« Quotidien » pour le quotidien), `video` (période : `2026-12-08`, `2026-W50`, `2026-12` ou `2026`), `path` (adresse dans l'API, avec compte), `url` (copie sans compte, seulement avec les clips des événements, sinon `null`), `bytes` | oui |
| `<p>/<caméra>/person_count` | nombre de personnes sur la dernière image analysée du mouvement en cours (`0` à sa fin, IA optionnelle) | oui |
| `<p>/<caméra>/recording` | `ON` / `OFF` | oui |
| `<p>/<caméra>/record_mode` | `Continu` / `Sur mouvement` / `Arrêté` | oui |
| `<p>/<caméra>/record_mode/set` | commande : une de ces valeurs, ou `continuous` / `motion` / `off` | — |
| `<p>/<caméra>/event/create` | commande : `PRESS` (30 s) ou un nombre de secondes (1 à 3600) : événement manuel ; `ON` en ouvre un jusqu'au `OFF` (une heure au plus), `OFF` termine ceux en cours (depuis la 2026.12.02) | — |
| `<p>/<caméra>/capture/take` | commande (n'importe quel message) : prend une image | — |
| `<p>/<caméra>/capture` | JPEG de la dernière image prise sur commande | oui |
| `<p>/<caméra>/snapshot` | JPEG du dernier événement | oui |
| `<p>/<caméra>/<objet>/snapshot` | JPEG de la dernière image où un objet de ce type (`person`, `car`, `dog`…) a été reconnu, cadres bleus de ces objets dessinés ; publié avant le passage de `person` à `ON` | oui |
| `<p>/<caméra>/crossing` | JSON de chaque passage d'une ligne : `line`, `direction` (`forward` / `backward`), `at_ms`, `today`, `object` (objet vu sur la ligne, lignes limitées à des objets ; sinon `null`) | non |
| `<p>/journey` | JSON de chaque trajet entre caméras terminé (Paramètres → Trajets) : `id`, `label`, `direction` (`arrival` / `departure` / `null`), `cameras` (dans l'ordre), `events`, `start_ms`, `end_ms` | non |
| `<p>/<caméra>/line/<ligne>/today` | passages de la ligne depuis minuit | oui |
| `<p>/<caméra>/line/<ligne>/present` | qui est à l'intérieur (lignes qui comptent les présences : entrées − sorties depuis minuit ou la remise à zéro) ; entité « Présents · ligne » | oui |
| `<p>/<caméra>/line/<ligne>/presence/reset` | n'importe quel message (commande) : remet le compte à zéro ; bouton « Remettre à zéro · ligne » | — |
| `<p>/<caméra>/ptz/preset/set` | nom d'une position enregistrée sur la caméra (commande) : la caméra motorisée y va ; sélecteur « Position PTZ » | — |
| `<p>/<caméra>/ptz/move` | `left`, `right`, `up`, `down`, `zoom_in` ou `zoom_out` (commande) : un court mouvement de la caméra motorisée ; boutons « PTZ … » | — |
| `<p>/<caméra>/event` | JSON à chaque début, mise à jour et fin d'événement | non |
| `<p>/detection` | `ON` / `OFF` (détection en marche / en pause sur toutes les caméras) | oui |
| `<p>/detection/set` | commande `ON` (reprendre) / `OFF` (mettre en pause) | — |
| `<p>/cameras_online` | nombre | oui |
| `<p>/disk_used_percent` | nombre | oui |
| `<p>/disk_low` | `ON` / `OFF` (un point de stockage à court d'espace) | oui |
| `<p>/storage_problem` | `ON` / `OFF` (un point de stockage inutilisable : partage non monté, en lecture seule, qui ne répond pas…) ; entité « Stockage dégradé » | oui |

Exemple de message `event` :

```json
{"id":2,"camera":"jardin","kind":"motion","start_ms":1793607714212,"end_ms":null,
 "score":0.17,"zones":["Allée"],"objects":[],"ongoing":true}
```

`kind` : `motion`, ou `manual` pour un événement créé par le bouton (score 0,
sans zones).

`objects` : objets reconnus par l'IA optionnelle (voir [AI.md](AI.md)), par
exemple `[{"label":"person","score":0.87,"bbox":[0.25,0.25,0.5,0.75],"zone":"Allée"}]` (`zone` : zone de détection où se trouve l'objet, s'il y en a une ;
`plate` : plaque lue sur un véhicule, `"AB123CD"`, avec la lecture des
plaques de [AI.md](AI.md) ; `plate_owner` : son nom quand c'est une plaque
connue) ; un
message `event` supplémentaire est publié quand l'analyse se termine.

Les messages de découverte sont publiés (retenus) sous
`homeassistant/<composant>/<client_id>/<caméra>_<entité>/config`.

## Comportement

- QoS 1 ; reconnexion automatique (1 s puis jusqu'à 30 s entre les essais) ;
  à chaque connexion, tout l'état est republié.
- Les messages ne bloquent jamais l'enregistrement : ils passent par une file
  bornée (1024) ; si le broker ne suit pas, des messages sont abandonnés et un
  avertissement est journalisé.
- Une commande `motion_detection/set` a le même effet que la case « Détecter
  les mouvements » de l'interface (réglage enregistré).

## Connexion chiffrée (TLS)

Cochez « Connexion chiffrée (TLS) » (ou `tls = true`) et utilisez le port TLS
du broker (8883 en général). Le certificat du broker est vérifié :

- avec les autorités de certification du système (certificat Let's Encrypt,
  etc.) ;
- ou avec le fichier PEM indiqué dans « Certificat d'autorité » (`ca_file`),
  pour un broker à certificat auto-signé.

Un certificat non reconnu est refusé (erreur « UnknownIssuer » dans l'état de
la connexion) : il n'existe pas d'option pour désactiver la vérification.
Testé avec Mosquitto 2 (listener TLS + mot de passe).

## Limites

- Pas de certificat client (authentification mutuelle TLS).
- Les noms des entités et des options du mode d'enregistrement sont en
  français (Home Assistant ne les traduit pas).
