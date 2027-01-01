<div align="center">

<img src="web/public/favicon.svg" width="112" height="112" alt="Logo RustNVR : un objectif de caméra à anneau cuivre">

# RustNVR

**Un enregistreur vidéo léger pour caméras IP, écrit en Rust.**<br>
H.264 / H.265 enregistrés **sans décodage ni réencodage**, Home Assistant par MQTT, tout se règle dans le navigateur.

[![Version](https://img.shields.io/github/v/release/Guiyomee/RustNVR?style=flat&label=version)](https://github.com/Guiyomee/RustNVR/releases/latest)
[![Téléchargements](https://img.shields.io/github/downloads/Guiyomee/RustNVR/total?style=flat&label=t%C3%A9l%C3%A9chargements)](https://github.com/Guiyomee/RustNVR/releases)
[![Stars](https://img.shields.io/github/stars/Guiyomee/RustNVR?style=flat&logo=github)](https://github.com/Guiyomee/RustNVR/stargazers)
[![Licence](https://img.shields.io/badge/licence-PolyForm%20Noncommercial-orange?style=flat)](#licence)
[![Discord](https://img.shields.io/badge/Discord-rejoindre-5865F2?style=flat&logo=discord&logoColor=white)](https://discord.gg/6aDKTM6pXY)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-un%20caf%C3%A9-FF5E5B?style=flat&logo=kofi&logoColor=white)](https://ko-fi.com/Q4Z62AA835)

**[▶ Démo en ligne](https://guiyomee.github.io/RustNVR/)** · **[Installer](#installation)** · **[Wiki](https://github.com/Guiyomee/RustNVR/wiki)** · **[Discord](https://discord.gg/6aDKTM6pXY)**

[English](README.md) · **Français**

</div>

<p align="center">
  <img src="docs/images/demo-overview.jpg" width="100%" alt="Vue d'ensemble : caméras, événements récents, stockage">
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/images/demo-events.jpg" alt="Événements avec leurs vignettes"></td>
    <td width="50%"><img src="docs/images/demo-camera.jpg" alt="Page d'une caméra, onglet Direct"></td>
  </tr>
  <tr>
    <td align="center"><sub>Les événements, avec ce que l'IA a reconnu</sub></td>
    <td align="center"><sub>Une caméra : direct, enregistrements, détection</sub></td>
  </tr>
</table>

<p align="center"><sub>Captures de la <a href="https://guiyomee.github.io/RustNVR/">démo en ligne</a> : caméras et événements fictifs, sans rien installer.</sub></p>

## Pourquoi RustNVR

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🪶 Léger</h3>
      Un seul programme ; la vidéo n'est jamais décodée pour être enregistrée. Face à Frigate sur la même machine, avec les mêmes caméras : <b>13 fois moins de mémoire, 2,7 fois moins de processeur</b> (<a href="#face-à-frigate">plus bas</a>).
    </td>
    <td width="50%" valign="top">
      <h3>🖱️ Tout dans l'interface</h3>
      Caméras (recherche sur le réseau, test de connexion avec aperçu en direct), stockage, détection, IA, MQTT, comptes, sauvegardes (enregistrements, images et réglages vers un partage, S3, un autre RustNVR ou un service en ligne par rclone — Google Drive, OneDrive… configuré dans l'interface, connexion comprise — chiffrées, instantanées ou programmées ; sauvegardes reçues consultables en lecture seule ; restauration de la configuration, de la base, des vidéos et des images depuis l'interface, sauvegardes vérifiées régulièrement). Aucun fichier de configuration à modifier au quotidien.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>💾 Vos disques</h3>
      Disque local, NAS (SMB, NFS), S3 ou SFTP, au choix par caméra, avec une rétention par destination et un repli sur le disque local quand le NAS manque.
    </td>
    <td valign="top">
      <h3>🏠 Home Assistant</h3>
      Par MQTT, sans intégration à installer : mouvement, objets reconnus, état, enregistrement, dernière image, PTZ. Toute l'interface dans la barre latérale de Home Assistant, ou RustNVR directement dans Home Assistant OS (<a href="https://github.com/Guiyomee/RustNVR-HomeAssistant">apps</a>).
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>🔁 Une seule connexion à la caméra</h3>
      RustNVR peut republier ses flux en RTSP, sans les convertir, pour Home Assistant, Frigate ou VLC.
    </td>
    <td valign="top">
      <h3>📦 Où vous voulez</h3>
      Docker, conteneur LXC Proxmox en une commande, service sur Debian / Ubuntu, app de Home Assistant OS (bêta) ; x86-64 et ARM 64 bits (Raspberry Pi 4 et 5).
    </td>
  </tr>
</table>

## Installation

### 🐳 Docker

Image `ghcr.io/guiyomee/rustnvr`, Linux x86-64 et ARM 64 bits :

```sh
mkdir rustnvr && cd rustnvr
curl -fsSLO https://raw.githubusercontent.com/Guiyomee/RustNVR/main/compose.yaml
echo 'RUSTNVR_WEB_PASSWORD=un-mot-de-passe-solide' > .env && chmod 600 .env
docker compose up -d
```

### 🧱 Proxmox VE

Un conteneur LXC, depuis le shell de l'hôte ; un menu propose tous les réglages :

```sh
bash -c "$(curl -fsSL https://raw.githubusercontent.com/Guiyomee/RustNVR/main/packaging/proxmox/rustnvr-lxc.sh)"
```

### 🐧 Debian / Ubuntu

Un service systemd :

```sh
sudo apt install curl ffmpeg
curl -fsSLO https://raw.githubusercontent.com/Guiyomee/RustNVR/main/packaging/install.sh
sudo bash install.sh
```

Puis `https://<serveur>:8080/`, compte `admin`. L'interface est en français, en anglais, en danois et en portugais du Brésil ; d'autres langues s'ajoutent par un fichier de traduction ([comment traduire](web/src/locales/README.md), en anglais).

> **Guide complet** dans le **[wiki](https://github.com/Guiyomee/RustNVR/wiki)** :
> [Docker](https://github.com/Guiyomee/RustNVR/wiki/FR-Docker) ·
> [Proxmox](https://github.com/Guiyomee/RustNVR/wiki/FR-Proxmox) ·
> [Debian / Ubuntu](https://github.com/Guiyomee/RustNVR/wiki/FR-Debian)

## Fonctions

| | |
|---|---|
| 🎥 **Enregistrement** | Continu ou sur mouvement (avec les secondes d'avant), H.264 et H.265, son AAC et G.711 ; écriture sûre et réparation automatique après une coupure |
| 📺 **Visionnage** | Centre de contrôle : toutes les caméras en direct avec leur son et un zoom numérique, un clic pour une vue en grand avec PTZ, « Parler » et ses événements ; direct dans le navigateur (≈ 0,5 s de retard), mur d'écrans, relecture avec timeline et plusieurs caméras synchronisées, exports MP4 |
| 🧠 **Détection** | Mouvement avec zones ; reconnaissance d'objets optionnelle : YOLOX intégré sur le processeur, une puce graphique Intel ou un Google Coral, ou DeepStack / CodeProject.AI ; plus exigeante la nuit si on le souhaite |
| 🕹️ **Caméras** | Motorisées (ONVIF PTZ), webcams USB, conversion sur la carte graphique (VAAPI, NVENC) pour les navigateurs sans H.265 |
| 🔐 **Administration** | Comptes administrateur / lecteur, HTTPS intégré, webhooks, API REST, vérification des nouvelles versions |

Liste détaillée, avec ce qui est vérifié et ce qui ne l'est pas : [docs/FONCTIONNALITES.md](docs/FONCTIONNALITES.md).

## Face à Frigate

Même machine virtuelle Debian, mêmes caméras réelles, 4 caméras en ligne de chaque côté ; enregistrement, détection de mouvement et reconnaissance d'objets activés partout (RustNVR : YOLOX-s intégré). Relevé `docker stats` (100 % = un cœur) :

| | Mémoire | Processeur |
|---|---:|---:|
| **RustNVR** | **162 Mio** | **16 %** |
| Frigate | 2,17 Gio | 45 % |
| | *13 fois moins* | *2,7 fois moins* |

C'est un relevé instantané : l'IA de RustNVR ne travaille que pendant les mouvements, et une moyenne sur 24 h reste à faire. Frigate fait aussi plus de choses : suivi des objets image par image, cartes NVIDIA pour sa propre IA, visages. RustNVR vise l'enregistrement fiable et économe.

## Limites connues

<details>
<summary>Ce que RustNVR ne fait pas (encore), ou fait avec des limites</summary>

- **Son** : AAC et G.711 (converti en Opus) ; les autres (G.726, G.722…) sont enregistrés sans son. Le son Opus se lit dans les navigateurs récents (Safari 17 et plus) ; non vérifié en HLS sur iPhone. Dans le direct WebRTC, seul le son des caméras G.711 passe (en Opus), pas l'AAC.
- **Images B / horodatages non monotones** : le segment est coupé (pas de réordonnancement).
- **Linux seulement** : x86-64 et ARM 64 bits ; pas de Windows ni de macOS.
- **`rtsps://`** non supporté (limite du client RTSP).
- **Recherche de caméras derrière un enregistreur (NVR)** : seul le canal 1 est trouvé ; réglez les autres caméras à la main (`channel=2`, `3`… dans l'adresse).
- **Paquets vidéo mal formés** (fragments sans début, comme sur une Reolink E1) : ignorés, l'image reste abîmée jusqu'à l'image clé suivante. Sur une caméra qui ne marque pas non plus la fin de ses images (bit RTP « marker »), le client RTSP échoue au paquet suivant : la session est relancée.
- **Rétention** par point de stockage et par caméra (âge, taille). L'index SQLite des enregistrements se reconstruit depuis les fichiers (au démarrage, puis toutes les 10 min) : un fichier copié à la main apparaît avec ce délai.
- **Détection de mouvement** : nécessite FFmpeg ; un événement continue ≈ 1 s après la sortie d'un objet (le fond se réadapte) ; un objet qui s'immobilise cesse d'être détecté après ≈ 1 s ; ombres, feuillage et pluie peuvent déclencher : réglez la sensibilité et les zones (depuis la 2026.12.01 : « Ignorer les petites taches » et « Seulement si l'IA reconnaît un objet », par caméra). Un événement en cours lors d'un arrêt brutal est clos à sa date de début.
- **Stockage distant** : NAS (écriture directe) ; S3 et SFTP par envoi des segments terminés (une minute de décalage avec des segments de 60 s), sans relecture depuis le distant ni rétention côté distant (utilisez les règles de cycle de vie du bucket, ou un nettoyage sur le serveur SFTP). Le segment en cours lors d'une panne du NAS est récupéré quelques minutes après son retour.
- **Direct WebRTC** : prototype, sans STUN/TURN : il faut un chemin UDP direct entre le navigateur et le serveur (réseau local ou VPN) ; une caméra H.265 passe par la conversion H.264 (FFmpeg). Testé seulement dans Edge.
- **Interface** : le direct H.265 et sa relecture sont convertis en H.264 si le navigateur ne décode pas le H.265 (FFmpeg ; quelques secondes d'attente par fichier relu, image réduite à 1280 px de large) ; sur iPhone, le direct demande iOS 17.1 ou plus (Managed Media Source ; ni lui ni la relecture HLS n'ont été essayés sur un vrai iPhone) ; réseau (adresse, HTTPS) et caméras de config.toml modifiables uniquement dans `config.toml`. Une coupure entre deux segments (reconnexion, enregistrement sur mouvement) reste visible : le lecteur saute au bloc suivant. Le direct H.265 converti repasse parfois de la puce graphique Intel au processeur à son démarrage (il marche, avec plus de processeur).
- **Mémoire** : l'IA sur la puce graphique Intel ajoute ≈ 350 Mo à RustNVR ; avec elle, donnez au moins 2 Go à un conteneur.

</details>

## Documentation

📖 **[Wiki : guide d'installation et d'utilisation](https://github.com/Guiyomee/RustNVR/wiki)** : caméras, stockage, détection, notifications, Home Assistant, comptes, dépannage.

Référence :
[MQTT](docs/MQTT.md) ·
[IA](docs/AI.md) ·
[Fonctionnalités](docs/FONCTIONNALITES.md) ·
[Développer](docs/DEVELOPPEMENT.md) ·
[Versions](CHANGELOG.md) ·
[Architecture](ARCHITECTURE.md) ·
[Interface](FRONTEND.md) ·
[API](API_CONTRACT.md) ·
[Choix techniques](docs/adr/0001-choix-techniques-fondamentaux.md)

## Développement

🤖 RustNVR est développé avec l'aide de [Claude](https://claude.com) (Anthropic), qui écrit une bonne partie du code. Les choix et les essais sur de vraies caméras sont faits par le mainteneur.

## Soutenir

💬 Un retour, une caméra qui ne marche pas, une idée : ouvrez une [issue](https://github.com/Guiyomee/RustNVR/issues) ou demandez sur [Discord](https://discord.gg/6aDKTM6pXY).

☕ Si RustNVR vous rend service :

<a href="https://ko-fi.com/Q4Z62AA835"><img height="36" src="https://storage.ko-fi.com/cdn/kofi6.png?v=6" alt="Buy Me a Coffee at ko-fi.com"></a>

## Licence

RustNVR est publié **avec son code source** sous la [licence PolyForm Noncommercial 1.0.0](LICENSE), depuis la version 2026.11.10 :

- ✅ **gratuit pour tout usage non commercial** : chez soi, dans un homelab, pour une association, l'enseignement ou la recherche ; on peut le lire, le modifier et le partager, en gardant la ligne `Required Notice` de [LICENSE](LICENSE) ;
- ✉️ **tout usage commercial demande l'accord écrit de l'auteur** : le vendre, lui ou une version modifiée, en faire un service payant, l'utiliser dans une entreprise ou l'intégrer à un produit. Demandez sur [Discord](https://discord.gg/6aDKTM6pXY) ou dans une [issue](https://github.com/Guiyomee/RustNVR/issues).

<details>
<summary>Versions précédentes, bibliothèques incluses, contributions</summary>

Les versions jusqu'à la 2026.11.09 ont été publiées sous MIT ou Apache 2.0 ([LICENSE-MIT](licenses/LICENSE-MIT), [LICENSE-APACHE](licenses/LICENSE-APACHE)) et le restent ; les contributions reçues sous ces licences sont incluses selon leurs termes. Le nom « RustNVR » et son logo ne sont couverts par aucune de ces licences.

Le programme compilé contient libopus (Xiph.Org et autres, licence BSD à 3 clauses : [LICENSE-libopus](LICENSE-libopus)) ; les archives de release contiennent aussi ONNX Runtime (Microsoft, licence MIT), TensorFlow Lite (Apache-2.0) et libedgetpu (Apache-2.0) avec leurs mentions.

En proposant une contribution, vous acceptez qu'elle soit distribuée sous la licence PolyForm Noncommercial 1.0.0 et que l'auteur puisse aussi la proposer sous d'autres conditions (une licence commerciale, par exemple).

</details>
