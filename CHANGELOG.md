# Journal des versions

Résumé de chaque version ; les notes complètes (captures, commandes,
précautions) sont sur la page de chaque
[release](https://github.com/Guiyomee/RustNVR/releases). Versions
« calendrier » : année.mois.numéro dans le mois.

## Non publiée

### Nouveautés
- **Reconnaissance de visages, début (expérimental, #47)** : une page
  « Visages » (administrateurs) parcourt les images déjà conservées par la
  reconnaissance d'objets sur une période choisie, y détecte les visages et
  regroupe ceux qui se ressemblent, pour essayer la reconnaissance intégrée sur
  ses vraies caméras. Deux modèles à licence claire, téléchargés comme YOLOX
  (YuNet BSD-3, SFace Apache-2.0) et tournant sur le processeur. Désactivé tant
  que les modèles ne sont pas téléchargés ; aucun service extérieur. Le
  regroupement sert à **trier** les visages par ressemblance, mais tous les
  visages trouvés s'affichent **à plat sur une seule page** (plus de groupes
  qui bloquent) et des réglages (sensibilité, confiance, taille minimale)
  s'adaptent aux caméras. On **enregistre une personne** en cochant les
  visages voulus : une **barre fixe en bas** indique le nombre sélectionné et
  attribue la sélection à une nouvelle personne **ou à une personne déjà
  enregistrée**. Les visages attribués restent **marqués du nom** de la
  personne et se **retirent d'un clic en cas d'erreur**. Les noms et visages
  de référence sont conservés (base chiffrable dans la sauvegarde), et la page
  liste les personnes enregistrées : on peut **cliquer sur une personne pour
  voir tous ses visages de référence et en retirer un par un** (utile pour
  nettoyer un visage mal classé), la renommer ou la supprimer.
  **Reconnaissance en direct (nouveau, éteinte par défaut, à activer dans
  Paramètres → Intelligence artificielle une fois les modèles téléchargés et
  au moins une personne enregistrée) :** quand une personne est détectée sur
  l'image d'un événement et que la reconnaissance en direct est active, RustNVR cherche les visages (YuNet),
  les compare aux personnes enregistrées (SFace, au plus proche sur plusieurs
  images de l'événement) et **étiquette l'événement avec le nom** reconnu
  (visible sur la carte de l'événement). N'enregistre jamais rien de plus que
  le nom et le score, ne touche pas l'enregistrement vidéo, et ne fait rien
  sans les modèles ni sans personne enregistrée. **Notification « personne
  vue » :** à la fin d'un événement, RustNVR publie sur **MQTT / Home
  Assistant** un capteur par personne enrôlée (« Vu (nom) », créé et retiré
  avec la personne) et un capteur « Visage inconnu » — chacun passe à « détecté »
  puis s'éteint tout seul quelques minutes plus tard, avec en attributs la
  caméra, le score et l'heure ; et un **webhook « Visage reconnu »** (à cocher
  dans Paramètres → Webhooks), soumis à l'interrupteur « Notifications » de la
  caméra, pour une alerte (mobile, Discord, ntfy, Telegram…) quand une personne
  connue ou un inconnu est reconnu. De quoi déclencher une automatisation « si
  Julie rentre… » ou « un inconnu à la porte ». **Correction :** sur un
  événement étiqueté, un bouton (administrateurs) permet d'**effacer** le nom
  ou de le **réattribuer** à une autre personne ; un **filtre « personne »** sur
  la page Événements montre « quand Julie est passée ». **Sauvegarde :** les
  personnes enrôlées (noms, empreintes, vignettes — données biométriques) sont
  incluses dans la **sauvegarde chiffrée** (Paramètres → Sauvegarde), pour ne
  pas les reperdre à une restauration ; une ancienne sauvegarde se restaure
  toujours.
- **Haut-parleur des caméras Reolink sans ONVIF** (E1 Pro) : « Parler »,
  « Message » et « Dire » passent par le protocole de Reolink (port 9000 de la
  caméra) quand elle n'annonce pas son haut-parleur en RTSP. Une Reolink qui
  dit ne pas savoir parler (RLC-410) n'a pas le cadre « Haut-parleur »
  (merci à cmathias27).
- **« Parler » sur l'image du direct** : quand une seule caméra est affichée
  en grand (sur sa page, seule sur le mur, en plein écran), un bouton micro en
  bas à gauche ouvre et ferme le micro. Seulement si la caméra a un
  haut-parleur et que le compte peut parler (merci à cmathias27).
- **Voir l'IA dans les réglages de détection** : un bouton « Voir l'IA »
  (Caméra → Détection) analyse l'image du moment et dessine les objets
  trouvés par-dessus l'éditeur de zones, de lignes et de masques, pour placer
  une zone là où une personne ou un véhicule apparaît vraiment. À la demande,
  sans analyse continue ; les objets que les filtres écarteraient sont
  dessinés en pointillé.
- **Direct WebRTC en H.265 sans réencodage** pour les navigateurs qui savent
  décoder le profil de la caméra (sinon conversion H.264 automatique, comme
  avant) : beaucoup moins de CPU sur les caméras H.265 (merci à wangfu91).
- **Alerte « caméra déplacée »** : si toute la vue d'une caméra change de
  structure et le reste (caméra bousculée ou tournée à la main, et non un
  simple changement de lumière), un badge « Caméra déplacée » apparaît et une
  notification part (Paramètres → Webhooks, comme « image figée »). Pendant un
  mouvement PTZ volontaire, rien n'est signalé.
- **Application installable (PWA)** : l'interface s'installe sur le téléphone
  ou le bureau (« Ajouter à l'écran d'accueil » / « Installer »), s'ouvre en
  plein écran avec son icône, sans passer par le navigateur. Issue #54
  (merci à cmathias27).
- **Page « Time-lapse »** dans le menu : les time-lapses de toutes les
  caméras (quotidiens, au choix et à la demande), classés par jour, avec un
  filtre par caméra. La vidéo se lit dans la page, « Précédent » et
  « Suivant » passent d'un jour à l'autre (merci à cmathias27).
- **Mode « Bureau »** (Paramètres → Interface → Disposition) : sur un grand
  écran, les pages s'ouvrent dans des fenêtres à déplacer, redimensionner,
  réduire, agrandir ou coller aux bords de l'écran, avec des icônes et une
  barre des tâches (CPU, RAM, débit reçu des caméras). Les fenêtres
  reviennent à leur place à la visite suivante. L'interface habituelle reste
  celle par défaut, et celle des téléphones. Un proxy qui ajoute
  `X-Frame-Options: DENY` empêche ce mode (merci à cmathias27).
- **Interface en portugais du Brésil** (Paramètres → Interface → Langue), avec
  les noms des entités Home Assistant et les notifications (merci à
  joanatas, #63 et #70, et à thiagoalcav pour sa relecture).
- **Centre de contrôle** : la vue d'ensemble, le mur d'écrans et la lecture
  sont réunis dans une seule entrée du menu, avec deux onglets « Direct » et
  « Lecture ». Toutes les caméras sont en direct (flux secondaires, rien
  n'est décodé sur le serveur), chacune avec son bouton son (coupé au
  départ, plusieurs caméras écoutables à la fois ; il dit si le son est
  absent du flux, illisible par le navigateur ou bloqué jusqu'au prochain
  clic) et une loupe de zoom numérique (molette, pincement, glisser, double
  clic). Un clic sur une vignette l'ouvre **en grand**, en direct : zoom
  jusqu'à ×8, flux secondaire ou HD, son, « Parler », PTZ et préréglages,
  messages du haut-parleur, ses événements des dernières 24 h et sa frise
  (un clic ouvre la lecture à cet instant), ← → pour la caméra voisine,
  Échap pour revenir à la grille. Le bouton « Lecture » de la vignette et le
  nom (page de la caméra) restent. Le mur d'écrans quitte le menu pour un
  bouton « Mur plein écran » (aussi sur téléphone) ; les adresses ne
  changent pas (`/`, `/mur`, `/playback`, liens Home Assistant). Barre du
  téléphone : Direct, Lecture, Événements, Plus ; en mode Bureau, Direct et
  Lecture partagent une fenêtre (merci à cmathias27, #66, pour ce centre de
  contrôle et toute la nouvelle interface : menu « IA », débit réseau,
  aperçus, petits écrans, page Stockage).
- **Menu « IA »** (administrateurs) : la reconnaissance d'objets, le modèle
  de vision, les visages en direct et le serveur MCP quittent les
  Paramètres pour leur propre page ; `/settings?section=ai` y mène, et la
  recherche des Paramètres retrouve « IA » et « MCP ».
- **Débit réseau en envoi et en réception** : la barre du haut (interface
  habituelle et mode Bureau) affiche « Réseau ↓ … ↑ … », mesuré sur la
  carte de la route par défaut (toute la machine, ou le conteneur sous
  Docker), au lieu du seul débit reçu des caméras. Au survol ou d'un clic,
  une bulle montre la courbe des deux sens sur 1 h, 24 h ou 7 jours.
  Statistiques → « Réseau (carte) » : reçu et envoyé (moyenne et pic par
  minute, gardés 7 jours), chaque sens masquable ; le débit actuel est aussi
  dans Paramètres → Système. `GET /api/v1/system` donne `network`.
- **Sauvegardes** (nouvelle page « Sauvegarde », administrateurs), façon
  « Hyper Backup » : des tâches qui copient les enregistrements, les images
  (vignettes, time-lapses), la base (événements, comptes, réglages) et la
  configuration (personnes enregistrées comprises) vers un disque ou un
  partage, un prestataire compatible S3 (Backblaze, Wasabi, OVH, Scaleway,
  Google Cloud Storage, MinIO…), un autre RustNVR ou un service en ligne par
  rclone. Au fil de l'eau (chaque enregistrement dès qu'il est terminé) ou à
  heures fixes, avec un débit maximal. Chiffrées avant l'envoi
  (ChaCha20-Poly1305, une clé par installation protégée par la phrase
  secrète et par une clé de secours imprimable), compressées au choix
  (zstd ; la vidéo n'est jamais réencodée). Elles suivent la rétention du
  serveur, ou gardent N jours, ou tout. Un disque mort ou non monté ne vide
  jamais une sauvegarde, trop de suppressions d'un coup attendent une
  confirmation, et un fichier qui ne passe pas est sauté sans arrêter la
  passe. Page : l'état d'un coup d'œil (tout va bien, en cours, en alerte,
  dernière réussite, règle 3-2-1), une carte par tâche (état, dernière et
  prochaine, progression, erreur en clair, Sauvegarder maintenant,
  Restaurer, Modifier, Vérifier, Tester, Supprimer), un assistant en cinq
  étapes (Quoi, Où, Quand, Conservation, Résumé), et les onglets Activité,
  Restaurer, Destinations, Recevoir et Secours. La sauvegarde automatique de
  la configuration devient une tâche comme les autres ; le fichier de
  configuration à télécharger reste dans Restaurer.
- **Suivi des sauvegardes en cours** (onglet Activité) : pour chaque tâche,
  le fichier en cours d'envoi (caméra, nom, type), sa progression et son
  débit sur les dernières secondes, puis le journal des fichiers envoyés
  (taille, débit, durée) ou en échec (raison), des débuts et fins de passe,
  et des messages de rclone (nouvelles tentatives, limites du service,
  statistiques). Gardé en mémoire (200 lignes par tâche), lu seulement
  quand l'onglet est ouvert. La cloche a une rubrique « Sauvegarde » (le
  fichier en cours et les 3 dernières lignes).
- **Alertes de sauvegarde** : une tâche qui ne démarre pas, n'a pas réussi
  depuis N heures (24 par défaut), attend une confirmation de suppressions
  ou dont la vérification trouve un fichier abîmé passe en alerte : bandeau
  sur toutes les pages, notification (et retour à la normale), nouveau type
  d'appel « Sauvegarde en alerte » des webhooks (Discord, ntfy, Telegram,
  JSON), et dans Home Assistant « Sauvegarde en alerte », « Dernière
  sauvegarde » et le bouton « Sauvegarder maintenant ».
- **Restauration depuis l'interface**, sans SSH, même sur une installation
  neuve une fois l'administrateur créé : depuis une tâche ou « Ouvrir une
  sauvegarde… » (phrase secrète ou clé de secours seule). Une version de la
  configuration (aperçu fichier par fichier), une copie de la base (prise
  au prochain démarrage, l'ancienne gardée à côté), des vidéos par caméra
  et par jours (vers une autre caméra au besoin, protégées de la rétention)
  et les images ; tâche de fond annulable. **Vérification** chaque semaine
  (réglable) et à la demande : quelques fichiers relus et déchiffrés en
  entier, et la dernière configuration ouverte.
- **Sauvegarde vers un autre RustNVR** (une autre maison, un ami) : le
  récepteur crée des origines (quota, garde minimale et maximale) et donne
  un code, affiché une seule fois, qui n'ouvre que son origine. Les
  enregistrements, images et événements arrivent tels quels, configuration
  et base restent chiffrées. Les caméras reçues se consultent (badge
  « copie de … », chronologie, lecture, export, événements), sans direct,
  sans MQTT ni notification.
- **Services en ligne par rclone** (Google Drive, OneDrive, Dropbox, pCloud,
  WebDAV, SFTP…), configurés dans l'interface : les questions de rclone une
  à une, la connexion OAuth sans navigateur sur le serveur (coller
  l'adresse de la page qui ne s'affiche pas, ou un jeton de `rclone
  authorize`), tester, modifier (secrets jamais affichés, gardés s'ils sont
  laissés vides) et supprimer. rclone est facultatif (1.56 au moins) : il
  est ajouté à l'image Docker, et une installation par `install.sh` propose
  « Installer rclone » (unité `rustnvr-rclone.path`, qui installe le paquet
  du système), sans redémarrer RustNVR. Tout le centre de sauvegarde vient
  de cmathias27 (#67) : merci !

### Améliorations
- **Captures d'image bien moins gourmandes** (signalé par cmathias27) :
  demander une photo réduisait et convertissait toutes les images depuis la
  dernière image clé, pour n'en garder qu'une ; seule la dernière l'est
  maintenant. Deux à quatre fois moins de processeur par capture en qualité
  complète dans nos essais, pour la même image. Les vignettes des événements et les
  images envoyées à l'IA en profitent aussi.
- **CPU de la barre du haut** en pourcentage du processeur entier (100 % =
  tous les cœurs occupés), et non plus d'un seul cœur. `GET /api/v1/system`
  donne le nombre de cœurs (`cores`). Issue #54 (merci à cmathias27).
- **Accueil sur téléphone** : les petites caméras sont en direct (sous-flux
  H.264, transmis tel quel) au lieu d'une photo toutes les 15 s, qui faisait
  décoder le flux principal par un FFmpeg à chaque fois. Les caméras H.265
  ou sans sous-flux gardent la photo, prise sur le flux le plus léger
  (merci à cmathias27).
- **Lecture** : un bouton « Direct » bascule entre les enregistrements et le
  direct de la caméra ; une tuile de l'accueil a un bouton « Lecture » qui
  ouvre cette page (merci à cmathias27).
- **Menu en deux groupes** : « Surveillance » (Centre de contrôle, Caméras,
  Événements, Images, Vidéos, Time-lapses) puis « Système » (Stockage, Sauvegarde,
  IA, Visages, Paramètres, À propos), dans le même ordre dans la barre latérale,
  le menu « Plus » du téléphone, le menu Applications et les icônes du mode
  Bureau. La page ouverte est marquée par une barre en plus de la couleur.
- **Même en-tête sur chaque page** : l'icône de la page, son titre, une
  phrase qui dit à quoi elle sert et les actions principales à droite, qui
  passent dessous sur un écran étroit.
- **Messages de confirmation** : « Enregistré », « Supprimé », flux perdu ou
  revenu… s'affichent quelques secondes dans un coin de l'écran, en plus de
  la cloche. Supprimer une position PTZ demande confirmation dans une
  fenêtre de RustNVR, et non plus dans la boîte du navigateur.
- Boutons, champs, onglets, fenêtres et menus harmonisés (un seul jeu de
  boutons, survol et focus clavier visibles, champs au même aspect, ombres
  légères). Les caméras du centre de contrôle se chargent en cases grises
  à la taille des vignettes ; « Réessayer » quand la liste ne se charge
  pas ; « Ajouter une caméra » directement dans la liste vide.
- **Pages lisibles sur petit écran** et dans les petites fenêtres du mode
  Bureau (onglet Caméras en fiches). Les points de stockage, la rétention et
  le seuil d'alerte passent des Paramètres à la page « Stockage » : l'état
  en haut, puis les points de stockage et leurs réglages, puis
  l'historique ; `/settings?section=storage` y mène.
- **Onglet Caméras** : un aperçu en direct de chaque caméra (flux
  secondaire, sinon une image rafraîchie), qui ouvre sa page.
- **Débits en Mo/s** : la carte réseau et les caméras (cartes, page
  Caméras, fiche, Statistiques) affichent leur débit en octets par seconde
  (Ko/s, Mo/s ; 1 Mo/s ≈ 8 Mbit/s), comme les tailles. Les réglages de
  débit (encodage USB, conversion H.264) restent en kbit/s.
- **Statistiques → Débit des caméras** : une courbe par caméra en plus du
  total, chacune à afficher ou masquer d'un clic.
- **Processeur de RustNVR sur toute la machine** dans les Statistiques
  (tuile, graphique, colonne par caméra) et la fiche Système, comme dans la
  barre du haut : 100 % = tout le processeur, et non plus un cœur. L'historique
  déjà enregistré reste juste.

### Sécurité et maintenance
- **Meilleure résistance aux connexions abusives**, mise à jour conseillée.
  L'interface accepte au plus 256 connexions à la fois par adresse. Derrière
  un reverse proxy, déclarez-le dans `web.trusted_proxies` : cette limite ne
  s'applique alors pas à lui.
- Sauvegardes : un jeton d'API ne peut ni régler, ni lancer, ni restaurer
  une sauvegarde, ni régler la réception ou les services en ligne. Modifier
  une tâche sans redonner sa clé S3 ou le code de l'autre RustNVR ne garde
  le secret que si la destination ne change pas ; la destination « un autre
  RustNVR » ne suit pas les redirections. Le code d'une origine est
  comparé en temps constant et n'ouvre que son dossier. Un dossier de
  réception qui contient déjà autre chose que des sauvegardes est refusé
  (ses fichiers auraient pu être effacés), et les options de rclone qui
  lancent un programme sur le serveur ne sont pas acceptées.
- **Changer un mot de passe révoque aussi les jetons d'API du compte**
  (signalé par cddu33) : jusqu'ici, seules ses sessions étaient fermées ; un
  jeton créé avant continuait de donner accès au compte, sans que rien ne le
  dise. Une case, cochée par défaut, permet de les garder (Paramètres →
  Utilisateurs, pour son mot de passe comme pour celui d'un autre compte ;
  `revoke_tokens` dans l'API). **Les intégrations qui utilisent un jeton
  (Home Assistant…) en demandent un nouveau après un changement de mot de
  passe.** La commande `rustnvr reset-password` les révoque aussi, sauf avec
  `--keep-tokens`.
- **Les essais de mot de passe d'un compte déjà connecté sont limités**
  (signalé par cddu33) : changer son mot de passe, ou activer et désactiver
  la double authentification, acceptait autant d'essais faux qu'on voulait —
  une session volée suffisait pour deviner le mot de passe, puis prendre le
  compte. Après 5 erreurs, il faut maintenant attendre 15 min, comme à la
  connexion. Seule la session qui se trompe est bloquée : on peut toujours se
  reconnecter et changer son mot de passe.
- **Des essais de connexion envoyés tous à la fois ne passent plus la limite**
  (signalé par cddu33) : les 5 échecs permis en 15 min (20 par compte)
  n'étaient comptés qu'après la vérification du mot de passe, qui est lente —
  40 essais simultanés étaient tous vérifiés. À la page de connexion, chaque
  essai est maintenant compté avant : 5 sont vérifiés, les autres refusés.
  Avec des identifiants HTTP Basic, 3 de plus au pire ; les scripts qui
  envoient plusieurs requêtes justes à la fois ne changent rien. Donner son
  mot de passe puis son code de double authentification ne compte jamais comme
  un échec. La republication RTSP refuse aussi les connexions déjà ouvertes
  par une adresse bloquée.
- **La mémoire prise par une image RTSP anormalement grande est plafonnée**
  (signalé par cddu33) : une caméra qui envoie une image dont le flux ne se
  termine jamais (fragmentation sans fin) pouvait faire grossir la mémoire
  sans limite (plusieurs Go en quelques secondes) et faire tomber un petit
  appareil (Raspberry Pi) par manque de mémoire. L'image est désormais
  abandonnée au-delà d'une taille largement supérieure à une vraie image clé
  4K (64 Mio), et l'enregistrement reprend à l'image clé suivante.
- **Le scan d'un fichier MP4 corrompu ne bloque plus** (signalé par cddu33) :
  un fragment annonçant un nombre d'échantillons énorme sans la table
  correspondante faisait tourner l'analyse des enregistrements très longtemps
  (et pouvait déborder un compteur). La table est maintenant vérifiée présente
  avant d'être lue, et le fichier est simplement ignoré s'il ne colle pas.
- **Les webhooks et les autres clients sortants ne suivent plus les
  redirections** (signalé par cddu33) : un serveur qui répondait par une
  redirection pouvait faire appeler par RustNVR une autre adresse (du réseau
  local compris) et lui transmettre l'adresse complète du webhook — souvent un
  jeton — comme referer. Une redirection est désormais une erreur qui demande
  l'adresse finale (le plus souvent `http://` → `https://`). Même règle pour le
  serveur CodeProject.AI / DeepStack, le modèle de vision Claude, les caméras
  ONVIF et le pont `rustnvr mcp`. **À vérifier** : un webhook dont l'adresse
  redirige ne part plus ; mettez l'adresse finale dans Paramètres → Webhooks.
  La vérification de mise à jour et le téléchargement des modèles suivent
  toujours les redirections, dont ils ont besoin.
- **Les variables d'environnement de secrets ne peuvent plus être nommées
  librement depuis l'API** (signalé par cddu33) : un `api_key_env` (IA) ou un
  `secret_access_key_env`/`password_env` (stockage S3/SFTP) envoyé par l'API
  n'est accepté que s'il est namespacé `RUSTNVR_AI_*` ou déjà enregistré pour
  la même adresse ; les variables propres au serveur sont toujours refusées.
  Empêche un appelant de faire lire une variable quelconque du serveur et d'en
  envoyer la valeur à une adresse qu'il choisit. `config.toml` n'est pas
  concerné : les installations existantes démarrent sans changement.
- **La lecture des réponses ONVIF résiste à une réponse malformée** (signalé
  par cddu33) : une caméra hostile pouvait renvoyer un document SOAP
  profondément imbriqué et faire déborder la pile (plantage du serveur) au
  premier parcours de l'arbre. L'analyseur borne désormais la profondeur
  d'imbrication (256 niveaux, très au-dessus d'une vraie réponse) et rejette
  proprement un document anormal. Sans effet sur les caméras normales.
- **Un mot de passe enregistré n'est plus réutilisé quand l'adresse d'une
  caméra, de MQTT ou d'un stockage S3/SFTP change** (signalé par cddu33) :
  modifier une caméra, MQTT ou une destination distante sans fournir de mot de
  passe ne conserve le secret enregistré que si l'adresse de destination ne
  change pas (pour MQTT, aussi : TLS toujours activé et même autorité de
  certification). Si l'hôte (ou l'endpoint, ou l'utilisateur) change, la
  requête est refusée afin que le mot de passe soit ressaisi, au lieu d'être
  réutilisé en silence (et envoyé à la nouvelle adresse) ou abandonné sans
  prévenir. Un mot de passe ONVIF réglé à la main, qui suivait l'hôte du flux
  principal, n'est plus envoyé à un nouvel hôte.
- **Une sauvegarde qui contient beaucoup de visages se restaure** : depuis
  que les personnes enregistrées y sont incluses, elle pouvait dépasser la
  taille acceptée à la restauration (1 Mio) ; la limite passe à 32 Mio. Une
  sauvegarde encore plus grosse est refusée dès sa création, avec la raison,
  et non le jour où on en a besoin.
- **Un jeton d'API ne lit plus les adresses ni les jetons des webhooks**,
  même avec tous les droits : comme pour les autres mots de passe enregistrés,
  seul un administrateur connecté à l'interface les voit. Un script qui
  renvoie la liste masquée garde les adresses enregistrées ; **pour changer
  une adresse ou un type d'envoi, il doit donner l'adresse et le jeton en
  entier**.
- **Assistant IA (MCP)** : le nom des personnes reconnues n'est donné qu'au
  niveau Administration, comme les plaques ; activer la reconnaissance de
  visages ou l'envoi d'images au modèle de vision demande maintenant
  l'accord de l'utilisateur (`confirm: true`).
- **Un jeton d'API en lecture seule ne lit plus les visages** : personnes
  enregistrées et vignettes lui sont refusées, même s'il appartient à un
  administrateur.
- **Supprimer une personne efface vraiment tout ce qui la concerne** : une
  case, cochée d'office, efface aussi son nom des événements passés ; une
  vignette que le stockage n'a pas pu effacer est signalée, puis réessayée
  toute seule ; ses capteurs disparaissent de Home Assistant même si MQTT
  était coupé à ce moment-là. Renommer une personne renomme aussi ses
  événements passés. Les sauvegardes déjà faites la contiennent encore.
- **Sans aucun compte, RustNVR ne répond plus qu'à son adresse IP ou à un nom
  local** (`nas`, `nvr.local`, `.lan`, `.home`, `.internal`…) : une page web
  piégée pouvait sinon l'atteindre depuis le navigateur de quelqu'un de la
  maison. **Si vous l'ouvrez sans compte par un autre nom** (domaine à vous,
  reverse proxy), ajoutez ce nom à `web.tls_names`, ou le proxy à
  `web.trusted_proxies`, dans `config.toml` ; avec un compte, rien ne change.
- Sons envoyés (Paramètres → Sons) : FFmpeg ne lit plus que des fichiers de
  son ou de vidéo, jamais une liste qui renvoie à d'autres fichiers.
- « Parler » : la taille d'un message de son envoyé au serveur est limitée
  (64 Kio, soit 4 s de son), pour qu'un compte ne puisse pas lui faire
  prendre beaucoup de mémoire ; de même pour le direct et l'état en temps
  réel (4 Kio, le navigateur n'y envoie rien).
- Le numéro de version affiché complète aussi le mois sur deux chiffres
  (2027.01.01 et non 2027.1.01), pour les mois de janvier à septembre.
- Durcissement : la suppression d'un son (Paramètres → Sons) vérifie
  désormais le format de l'identifiant avant de toucher au fichier (défense
  en profondeur ; l'identifiant était déjà borné par l'index).
- Interne : l'analyse des jeux de paramètres vidéo (SPS/PPS/VPS) est
  désormais partagée entre la republication RTSP et WebRTC au lieu d'être
  recopiée (merci à wangfu91).

### Corrections
- **Vidéo d'un événement reçue 5 minutes trop tard** : quand l'événement
  se terminait juste entre deux fichiers d'enregistrement, la vidéo (webhooks,
  Home Assistant) attendait un fichier qui ne venait pas.
- **Caméra qui ne se connectait plus depuis la 2026.12.03** (Yi avec
  yi-hack, signalé par bastgau) : une caméra qui annonce un niveau H.264 trop
  bas pour la taille de son image est de nouveau acceptée.
- **Reolink Duo 2 et RLC-840A : direct, enregistrement et rediffusion RTSP
  coupés toutes les quelques secondes** (#68, signalé par davidh0480). Ces
  caméras ajoutent après leurs paramètres vidéo des octets sans signification,
  qui changent sans cesse ; RustNVR n'y voit plus un changement de format.
- **App Home Assistant redémarrée en boucle par le chien de garde** (#68) : le
  contrôle de santé échouait, faute de voir les mots de passe donnés au
  démarrage de l'app. Il n'en a plus besoin.
- **Sauvegarde en continu : les vidéos ne partaient plus** pendant qu'une
  passe envoyait autre chose, par exemple les miniatures après un
  rattrapage vers Google Drive. Les segments attendaient la fin de la
  passe, et au-delà de 256 en attente ils n'étaient repris qu'à la passe
  complète du lendemain, sans rien dire. Chaque sauvegarde en continu a
  maintenant son envoi « direct » : un segment terminé part aussitôt, quoi
  que fasse la passe (même débit maximal, jamais deux envois du même
  fichier). Une file d'attente pleine est signalée dans Activité et rattrapée
  une minute après la passe en cours.
- **« En attente » dit la vérité** : le nombre compte aussi les vidéos qui
  attendent d'être envoyées en continu, plus seulement le rattrapage d'une
  passe complète. La carte de la sauvegarde montre le **retard des vidéos**
  (« Vidéos à jour » ou « Vidéos en retard de 12 min ») ; au-delà de 30 min,
  la sauvegarde passe en alerte (cloche, MQTT, webhooks) : la connexion ne
  suit pas l'enregistrement, ou la destination ne répond pas (merci à
  cmathias27, #69).
- **Caméra motorisée et véhicules garés** (signalé par gogui63) : une caméra
  qui tourne (suivi d'une cible, patrouille) puis revient à sa position
  habituelle oubliait la voiture garée et la recomptait comme un nouvel
  événement « Voiture » à chaque retour. RustNVR garde maintenant la mémoire
  des places en tournant : une voiture retrouvée au même endroit reste
  « garée », une caméra qui regarde ailleurs ne se trompe pas, et une place
  non revue finit par être oubliée comme avant. À utiliser avec « Retenir les
  véhicules garés » (Réglages → Objets à reconnaître).
- **Time-lapses** : une conversion abandonnée au bout de 3 h n'est plus
  retentée automatiquement (jusqu'à quatre fois 3 h de calcul pour un
  time-lapse au choix). « Préparer » permet toujours de la relancer
  (merci à cmathias27).
- **Direct** : les huit places par caméra sont partagées entre WebSocket et
  WebRTC, avec ou sans conversion ; quand le direct H.265 n'aboutit pas, le
  lecteur bascule une fois sur la conversion H.264 (merci à wangfu91).
- **Caméras qui n'annoncent pas leurs paramètres vidéo dans le SDP** (serveurs
  LIVE555 comme l'Aqara G100, certaines Foscam) : RustNVR garde la connexion
  et attend les SPS/PPS envoyés dans le flux (jusqu'à l'image clé suivante)
  au lieu d'échouer aussitôt avec « video parameters unavailable », puis de
  réessayer avec un délai croissant jusqu'à retomber par chance sur une image
  clé (démarrage parfois > 30 s). L'attente a son propre budget (60 s), plus
  long que l'intervalle habituel entre images clés ; le test de connexion
  attend aussi, borné par le délai d'inactivité. Issue #60 (merci à kodehart),
  délai dédié repris de la PR #64 (merci à cddu33).
- **Les adresses des webhooks sont chiffrées elles aussi** quand une clé est
  donnée (`RUSTNVR_SECRET_KEY` ou `RUSTNVR_SECRET_KEY_FILE`) (signalé par
  cddu33) : elles contiennent souvent le secret (Discord, Slack, sujet ntfy
  privé, `?token=…`), mais restaient en clair dans `webhooks.ui.toml`. Celles
  déjà là sont chiffrées au démarrage suivant ; sans clé, rien ne change. Une
  version plus ancienne ne sait pas lire une adresse chiffrée et refuse de
  démarrer : avant d'y revenir, faites une sauvegarde (elle garde les adresses
  en clair dans son propre chiffrement), retirez `webhooks.ui.toml`, puis
  restaurez-le depuis l'ancienne version.
- **Le journal et le bouton « Essayer » ne répètent plus l'adresse d'un
  webhook citée par le serveur dans sa réponse d'erreur** (signalé par
  cddu33) : certains serveurs renvoient le chemin appelé (« webhook "abc"
  inconnu »), qui est souvent le secret.

## 2026.12.03 (2026-12-30)

### Nouveautés
- **Notifications : la vidéo seule, son texte au choix, et la langue de
  RustNVR** (issue #53, merci à joanatas ; Paramètres → Webhooks, pour
  Discord, ntfy et Telegram)
  - Une case « La vidéo seule, sans l'alerte du début », sous « Envoyer
    aussi une courte vidéo » : un seul message par événement, la vidéo, une
    fois l'événement fini. Si elle ne peut pas être faite ou envoyée,
    l'alerte part à sa place. Décochée par défaut.
  - « Personnaliser les messages » a une entrée « Vidéo de l'événement » :
    titre, texte, priorité ntfy, sans son sur Telegram.
  - Les messages suivent la « Langue de RustNVR » (Paramètres →
    Interface) : français, anglais ou danois, noms des objets, états
    (`{etat}`) et date compris. Non choisie : français, comme avant. Le
    JSON des webhooks ne change pas.
- **Une phrase qui décrit l'événement, et un second avis sur les
  personnes, par un modèle de vision** (en test ; Paramètres →
  Intelligence artificielle → Modèle de vision) : la meilleure image
  d'un événement peut être envoyée à un modèle de langage qui voit les
  images, au choix : Ollama sur le réseau local, un service à l'API
  d'OpenAI (OpenAI, Mistral, OpenRouter, LM Studio…) ou Claude. Il en
  revient une phrase dans la langue de RustNVR (« Un livreur dépose un
  colis devant la porte »), gardée avec l'événement, publiée sur MQTT et
  dans les webhooks ; et, si la caméra le demande, un second avis : une
  personne que le modèle ne voit pas est écartée. Par caméra (Réglages →
  Objets) : les objets qui déclenchent l'envoi. La phrase s'affiche sous
  l'événement ; un bouton (œil) dans Événements décrit un événement à la
  demande. Une limite d'images par heure borne le coût
  d'un service payant ; une panne ne bloque jamais l'événement. Aussi par
  l'API (`POST /api/v1/events/{id}/describe`) et l'outil MCP
  `describe_event`. Le modèle se choisit dans la liste de ceux du service
  (pour Ollama, ceux qui voient les images) ; Ollama garde le modèle chargé
  30 min (réglable) pour répondre en quelques secondes ; la phrase ne dit
  que ce qui se voit, sans deviner d'intention. Un webhook « Description »
  envoie la phrase avec l'image envoyée au modèle.
- **Les voitures garées ne font plus d'événements** : une case par caméra
  (Réglages → Objets à reconnaître, « Retenir les véhicules garés »). Un
  véhicule déjà vu immobile au même endroit dans un événement précédent est
  marqué « garé » : il reste affiché (« Voiture (garée) », cadre en
  pointillé) et compté dans « Voiture (nombre) », mais un mouvement ailleurs
  ne devient plus un événement « Voiture », le capteur Véhicule de Home
  Assistant et les webhooks ne réagissent pas, et l'IA continue de chercher
  le chat qui passe devant. La voiture qui arrive ou repart compte
  toujours. La nuit, une voiture que l'IA ne voit plus n'est pas oubliée
  pour autant, et une voiture retrouvée par le regard plus près garde sa
  place. La mémoire des places est perdue quand RustNVR redémarre.
- **Le mouvement est ignoré quand la caméra tourne** : une caméra
  motorisée qui tourne change toute l'image, ce que la détection prenait
  pour du mouvement, jusqu'à quelques secondes après l'arrêt. Pendant la
  rotation (par RustNVR, par l'application de la caméra ou en ronde) et
  10 s après, ce mouvement ne crée plus d'événement, puis le fond est
  réappris sur la nouvelle vue. Actif par défaut ; une case par caméra
  (Réglages → Déclenchement → avancé) le désactive. Sur une caméra
  motorisée, les réglages Zones, Lignes de passage et Masques rappellent
  qu'ils restent fixes dans l'image et ne suivent pas la caméra quand elle
  tourne (suivi des personnes, patrouille, positions).
- **Revoir de près les personnes éloignées** : une case par caméra
  (Réglages → Objets à reconnaître, « Revoir de près les personnes
  éloignées ») fait analyser une seconde fois chaque petite personne
  reconnue au loin, sur un carré du flux principal autour d'elle ; si l'IA
  ne l'y retrouve pas, elle est écartée. Un poteau ou une forme sombre pris
  pour quelqu'un au fond du jardin ne fait plus d'événement « Personne ».
  Une analyse de plus par petite personne ; les personnes proches ne sont
  pas revues.
- **Compteurs d'objets par sorte et par zone dans Home Assistant**
  (issue #42) : avec l'IA, un capteur par objet coché dans « Objets à
  reconnaître » de la caméra (« Voiture (nombre) », « Chien (nombre) »…)
  et un par zone de détection (« Voiture · Allée (nombre) »), le nombre vu
  sur la dernière image analysée, comme « Personnes ». MQTT :
  `<préfixe>/<caméra>/count/<objet>` et
  `<préfixe>/<caméra>/zone/<zone>/count/<objet>`. Une case « Garder les
  nombres d'objets à la fin du mouvement » (Réglages → Objets à
  reconnaître) les laisse à leur dernière valeur au lieu de 0 : une voiture
  garée reste comptée.
- **Les détections de la caméra elle-même (ONVIF)** : une nouvelle rubrique
  « Détections de la caméra (ONVIF) » dans les réglages de la caméra montre ce qu'elle détecte d'elle-même (personne,
  véhicule, animal, visage, visiteur, colis, mouvement), y compris ce qu'elle
  envoie sans l'annoncer (la sonnette Reolink), avec un bouton « Relire ».
  Une détection cochée fait un événement « Caméra » avec son étiquette
  (« Personne (caméra) ») : enregistrement sur mouvement, notifications,
  MQTT et Home Assistant (capteurs Mouvement, Personne, Véhicule, Animal).
  Si RustNVR voit déjà un mouvement, l'étiquette s'ajoute à cet événement au
  lieu d'en faire un second ; l'IA, si elle tourne, regarde quand même la
  vignette. Sur une caméra avec des zones et l'IA, ce sont les zones de
  RustNVR qui décident : la caméra déclenche tout de suite (enregistrement),
  mais sa personne, son véhicule ou son animal ne comptent qu'une fois que
  l'IA les trouve dans une zone (un passant dans la rue ne fait plus
  « Personne ») ; visiteur, visage et colis comptent toujours. Rien n'est
  coché au départ. Ce que la caméra propose dépend
  d'elle : une EZVIZ H8c n'envoie que le mouvement. Dans les webhooks, le
  filtre Objets a une ligne « Détectés par la caméra elle-même » (Véhicule,
  Animal, Visage, Visiteur, Colis), et l'appel « Objets reconnus » attend
  l'image.
- **Choisir, caméra par caméra, ce qui déclenche les événements** :
  Réglages → Déclenchement, « Déclenché par » RustNVR (sa détection de
  mouvement), la caméra (ses détections ONVIF) ou les deux. Avec la caméra
  seule, RustNVR n'analyse plus son image (pas de décodage FFmpeg). Avec les
  deux, un nouveau mouvement vu par RustNVR pendant une longue détection de
  la caméra fait analyser des images tout de suite : une personne qui passe
  au milieu d'une détection de plusieurs minutes n'attend plus l'image
  suivante, prise toutes les 30 s. Une caméra déjà réglée garde la
  détection de RustNVR.
- **Couper l'IA pour une caméra** : Réglages → Objets, « Reconnaître les
  objets (IA) sur cette caméra ». Décoché, aucune image de cette caméra
  n'est analysée ; seuls comptent les objets que la caméra donne elle-même,
  utile pour une sonnette qui reconnaît déjà les personnes.
- **Filtrer les événements par plaque connue** : page Événements, la liste
  « Plaque connue » donne les noms des plaques connues (Paramètres → IA,
  « Lire les plaques ») ; en choisir un ne montre que les passages de cette
  voiture. Idée de gogui63 sur Discord.
- **« Quoi de neuf » après une mise à jour** : un petit bandeau en bas à
  droite résume la nouvelle version (nouveautés, corrections, choses à
  faire) et ouvre une fenêtre qui la détaille, par rubrique, avec des liens
  vers les pages concernées. Montré une fois à chaque compte (retenu par le
  serveur, sur tous les appareils) ; les versions sautées sont regroupées ;
  une version qui demande une action ouvre directement la fenêtre pour les
  administrateurs ; une version de corrections seules ne dérange personne.
  Toutes les versions restent dans « À propos ». Remplace l'ancien bandeau
  « RustNVR a été mis à jour ».
  Proposé et écrit par gogui63 (PR GitHub #43).
- **Page Paramètres rangée** : les rubriques sont regroupées (Vidéo,
  Stockage, Connexions, Comptes, Système) qui se replient d'un clic (le
  navigateur s'en souvient), avec une recherche (« reseau », « gpu »,
  « 8554 »… trouvent la bonne rubrique) ; sur téléphone, la liste
  devient un menu déroulant. L'ancienne rubrique « Réseau » est coupée en
  trois : « Direct vidéo » (conversion H.264, carte graphique),
  « Republication RTSP » et « Accès et HTTPS ». « Général » s'appelle
  « Interface ». Dans « Enregistrement », les réglages rarement utiles (taille
  d'un fragment, file d'images, saut d'horodatage, nouvel essai, et les délais
  de connexion des caméras de l'ancienne rubrique « Caméras ») sont repliés
  sous « Réglages avancés ». Les anciens liens (`?section=network`,
  `?section=cameras`) mènent à la nouvelle place.
- **Réglages d'une caméra rangés comme les Paramètres** : les onglets
  Détection, Configuration et ONVIF de la page d'une caméra deviennent un seul
  onglet « Réglages », avec ses rubriques à gauche en groupes repliables et
  une recherche : Caméra (connexion), Détection (mouvement, détections de la
  caméra, zones, lignes de passage, masques, programmation), Reconnaissance
  (objets à reconnaître) et Prévenir (notifications et time-lapse). Un seul
  bouton « Enregistrer » pour tous les réglages de détection, quelle que soit
  la rubrique ; les cases rares (petites taches, image figée, photo pleine
  résolution) sont sous « Réglages avancés ». Le bouton « Zones de
  mouvement » ouvre la rubrique des zones.
- **Langue de RustNVR, et noms Home Assistant traduits** : Paramètres →
  Interface → « Langue de RustNVR » (administrateurs, ou `web.language`
  dans `config.toml`). Les entités Home Assistant prennent leurs noms dans
  cette langue (« Motion », « Cameras online »… en anglais) et les
  navigateurs qui n'ont pas choisi de langue l'utilisent. Non choisie, rien
  ne change : noms en français. Les identifiants des entités ne changent
  pas. L'état du « Mode d'enregistrement » suit la langue ; une commande dans
  une autre langue est toujours acceptée, mais une automatisation qui compare
  l'état à « Continu » est à revoir si on passe en anglais. Les textes sont
  ceux des fichiers de traduction (clés `homeAssistant.*`).
- **Interface en danois complète** : les 383 textes ajoutés depuis la
  2026.12.02 (modèle de vision, MCP, détections ONVIF, sons et parole,
  Paramètres rangés, Quoi de neuf, noms des entités Home Assistant…), qui
  s'affichaient en anglais, sont traduits (traduction à relire par Bent).
- **App Home Assistant : le port de la republication RTSP** : dans l'app,
  Paramètres → Republication RTSP et les adresses de la caméra rappellent
  que le port doit aussi être ouvert dans la carte Réseau de l'app (champ
  caché tant qu'il est vide), et qu'un autre numéro (8555…) convient si
  Frigate a déjà le 8554. Issue GitHub #37.
- **Parcourir les enregistrements en glissant sur la frise de Lecture** :
  au survol d'une partie enregistrée, une image montre ce que filmait la
  caméra à cette seconde ; en glissant (souris ou doigt), l'image suit, et
  la vidéo saute à l'instant choisi au lâcher. Même image sur la frise de
  la vue d'ensemble, qui ouvre la Lecture à cet instant au lâcher. Les
  images sont faites par FFmpeg à la demande, une à la fois, et gardées une
  semaine. Idée de
  robertklep sur le forum Home Assistant.
- **Parler par la caméra** : sur la page d'une caméra qui a un haut-parleur
  (backchannel ONVIF, comme la sonnette Reolink), un cadre « Haut-parleur »
  à droite du direct avec un bouton « Parler » : un clic ouvre le micro et la voix part aussitôt, jusqu'au clic
  suivant. Une caméra qui annonce un haut-parleur sans accepter de l'ouvrir
  (EZVIZ H8c) n'a pas de bouton. Le son du direct est
  coupé pendant ce temps. Le navigateur ne donne le micro qu'en HTTPS. Les
  administrateurs peuvent toujours parler ; un lecteur, seulement avec la
  case « Peut parler » de Paramètres → Comptes. Une personne à la fois par
  caméra. Issue GitHub #26 (Tapo et Home Assistant plus tard).
- **Messages enregistrés pour les haut-parleurs** : Paramètres → Sons garde
  des sons à jouer par le haut-parleur des caméras (carillon, bip et alarme
  fournis ; ajoutez les vôtres depuis un fichier MP3, WAV, OGG… ou en
  enregistrant au micro, 60 s au plus). Dans le cadre « Haut-parleur » de la
  page d'une caméra, un menu « Message » à côté de « Parler » ; dans Home Assistant, un sélecteur « Message » et
  un bouton « Jouer le message » par caméra avec haut-parleur (et
  `rustnvr/<caméra>/sound/play` avec le nom d'un son pour les
  automatisations) ; outil `play_sound` pour l'assistant IA. Mêmes droits
  que « Parler ».
- **Synthèse vocale pour les haut-parleurs** : un texte tapé est dit par le
  haut-parleur de la caméra. Paramètres → Sons → « Installer la synthèse
  vocale » télécharge une fois Piper et la voix de la langue de RustNVR
  (français, anglais ou danois ; anglais pour les autres langues, environ
  90 Mo) ; ensuite tout se fait sur le serveur, sans Internet. Champ
  « Dire » dans le cadre « Haut-parleur », texte « Texte à dire » dans
  Home Assistant (`rustnvr/<caméra>/sound/say`), outil `say` pour
  l'assistant IA. Mêmes droits que « Parler ».
- **Assistant IA (MCP) et réglages ONVIF** : deux outils de lecture,
  `get_onvif_detections` (ce que la caméra détecte elle-même, celles
  choisies, l'écoute) et `get_camera_device` (marque, modèle, firmware) ;
  `get_camera_motion` et `update_camera_motion` décrivent maintenant les
  réglages « Déclenché par », les détections de la caméra, « pas d'IA » et
  la photo de la caméra, que l'assistant peut donc changer.
- **Son du direct activé à l'ouverture** : sur la page d'une caméra et sur
  le mur à une caméra, le son démarre tout seul ; le bouton du son le coupe
  et ce choix est gardé par le navigateur pour les directs suivants. Une
  page ouverte depuis un lien ou rechargée démarre coupée (règle des
  navigateurs) et le son vient au premier clic.
- **Dupliquer une caméra** : bouton « Dupliquer » dans Réglages → Caméra
  et dans la liste de la page Caméras : « la même caméra, à une autre
  adresse ». Le formulaire d'ajout s'ouvre avec ses réglages (flux,
  enregistrement, ONVIF) ; on donne la nouvelle adresse IP dans un seul
  champ, qui la remplace dans les URL des flux, et on retape le mot de
  passe, qui n'est jamais copié. La copie reprend aussi les réglages de
  détection (objets, IA, « Déclenché par », programmation, timelapses), ses
  zones, masques et lignes de passage (case à décocher si la copie filme un
  autre endroit), les webhooks limités à la caméra et les comptes Lecteur
  qui la voyaient. Idée de jfc sur Discord.

- **Réglages : plus de changements perdus sans le voir** (idée de gogui63
  sur Discord) : dans les Paramètres et les Réglages d'une caméra, dès
  qu'un réglage change, une barre « Changements non enregistrés » avec
  Annuler / Enregistrer reste en bas de l'écran pendant le défilement.
  Changer de rubrique, d'onglet ou de page sans enregistrer demande d'abord
  (« Quitter sans enregistrer » ou « Rester ») ; fermer ou recharger
  l'onglet fait poser la question par le navigateur. La liste des rubriques
  reste visible à gauche pendant que la rubrique défile (avec son propre
  défilement si elle est plus haute que l'écran).

### Corrections
- **« Fin de l'événement » et sa vidéo reçues deux fois** (Discord, ntfy,
  Telegram, webhooks) quand un événement très court finissait avant que sa
  vignette ou son analyse par l'IA soit prête : une seule fois maintenant.
- **Vidéo d'un webhook réglé sur « Objets reconnus » seulement** : elle
  n'est plus envoyée pour un simple mouvement, sans objet reconnu. L'envoi
  d'une vidéo a aussi 60 s au lieu de 10, pour les connexions lentes.
- **Direct : une caméra qui annonce un son sans l'envoyer s'affiche** : la
  page de la caméra restait sur « Connexion au direct… », sans erreur,
  parce que le navigateur attendait ce son avant de montrer l'image (caméras
  EZVIZ). Après 3 s sans rien de lisible, le direct repart sans le son.
- **Événements : une vignette ne déborde plus sur ses voisines** : une
  longue ligne d'objets (« Voiture 94 % (Allée), Personne 91 % (Allée),
  Visiteur (caméra), Voiture (garée) ») élargissait la vignette, qui
  recouvrait les suivantes et agrandissait toute la ligne de la grille. Elle
  est de nouveau coupée par « … », comme depuis l'issue #23.
- **Direct WebRTC : l'image ne reste plus noire quand le son arrive à
  part** : le lecteur remplaçait la vidéo par le son quand ils arrivaient
  dans deux flux distincts (merci à wangfu91, PR #51 sur GitHub).
- **Un long mouvement ne cache plus ce qui arrive ensuite** : l'IA
  s'arrêtait au premier objet trouvé dans un événement. Pendant un
  mouvement d'une heure signalé par la caméra, le chien du début cachait la
  personne passée plus tard. Elle regarde maintenant une image toutes les
  30 s (« surveiller ») tant que l'événement dure : une nouvelle sorte
  d'objet est ajoutée à l'événement, à Home Assistant, et envoyée aux
  webhooks qui la veulent (« Objets reconnus » de nouveau).
- **Deux RustNVR sur le même Home Assistant** : l'appareil du NVR prend le
  nom de son identifiant client MQTT quand ce n'est pas celui par défaut
  (« rustnvr-test » au lieu d'un second « RustNVR »). Une installation
  avec l'identifiant par défaut ne change pas.

### Sécurité et maintenance

Trois correctifs, signalés en privé par boscorelly (merci à lui).

- **Un jeton d'API n'accède plus aux sauvegardes** : un jeton complet d'un
  administrateur pouvait télécharger une sauvegarde, avec tous les mots de
  passe, et en restaurer une. C'est refusé à tous les jetons (403), comme
  l'installation d'une version ; ces actions demandent une connexion avec le
  mot de passe.
- **Mise à jour depuis l'interface : jamais vers une version plus ancienne**
  (Debian, Proxmox) : l'installeur d'une ancienne version, avec ses défauts
  corrigés depuis, pouvait être relancé avec les droits root. Un retour en
  arrière se fait en root dans un terminal
  (`rustnvr-update --version v2026.12.02`).
- **Une connexion ouverte se ferme avec ce qui l'a ouverte** : le direct
  (WebRTC compris), l'état en temps réel et « Parler » s'arrêtent en
  quelques secondes après une déconnexion, un jeton révoqué ou un mot de
  passe changé, et si les droits ne peuvent plus être lus.
- **Comptes lecteurs** : les réglages de l'IA (plaques connues et leur
  propriétaire, adresse du serveur) sont réservés aux administrateurs, et un
  lecteur limité à certaines caméras ne voit plus les trajets des autres. La
  liste « Plaque connue » d'Événements n'est donc plus proposée aux
  lecteurs ; la recherche par plaque reste.
- **Un compte lecteur ne reçoit plus l'adresse des caméras** : la liste des
  caméras (API et mises à jour en direct) donnait à tous les comptes, lecteurs
  et jetons en lecture seule compris, l'adresse RTSP complète d'une caméra
  ajoutée depuis l'interface (chemin et paramètres, où certaines caméras
  mettent un jeton) et son nom d'utilisateur. Seuls les administrateurs les
  reçoivent maintenant, comme le serveur MCP le faisait déjà.
- **Blocage des mots de passe devinés renforcé** : la page publique d'état
  de connexion vérifiait des identifiants HTTP Basic sans compter les
  échecs, ce qui permettait d'essayer des mots de passe sans limite ; et un
  compte connecté pouvait remettre à zéro le compteur d'un autre compte en
  envoyant ses identifiants à côté de sa session. Les échecs comptent
  désormais partout, et une session n'efface plus rien. Un nom de compte
  inconnu en Basic prend aussi le même temps qu'un mauvais mot de passe
  (on ne peut plus savoir quels comptes existent).
- **Plus de chemin RTSP dans le journal** : quelques messages de la
  bibliothèque RTSP (flux inconnu signalé par une sonnette Reolink, SDP
  illisible, fin de session) écrivaient l'adresse complète de la caméra,
  avec le nom de son flux. Ils n'en gardent que `rtsp://hôte:port`, comme
  le reste du journal.
- Bibliothèques mises à jour : tokio 1.54.2, rustls 0.23.49 (en TLS 1.3,
  une clé post-quantique est proposée en plus de la clé classique),
  icônes de l'interface (lucide-react 1.94.0), puis tracing 0.1.45,
  tracing-subscriber 0.3.24, object_store 0.14.3, tract-onnx 0.23.12,
  zip 9.10.0, tar 0.4.47, zune-jpeg 0.5.17, vite 8.4.4, TypeScript 7.1.2.
  Proposées par Dependabot (PR GitHub #45, #46, #48, #49 et #50).
- Bibliothèques mises à jour une seconde fois (29/12) : tokio 1.55.1,
  russh 0.67.1 (envoi SFTP ; sa bibliothèque RSA est désormais la version
  corrigée), str0m 0.26.0 (WebRTC), anthropic 0.5.0, quick-xml 0.43.0,
  h264-reader 0.10.0, vite 8.4.6, lucide-react 1.96.0.
- **Lecture des caméras (retina 0.4.23)** : en H.265, plus d'images en
  double horodatage avec la Tapo C560WS, et les flux à plusieurs couches
  temporelles sont mieux lus. Les corrections de RustNVR (Tapo C200 v2,
  paquets invalides, adresses jamais écrites dans le journal) sont gardées.

## 2026.12.02 (2026-12-15)

### Nouveautés
- **Serveur MCP pour les assistants IA** (Paramètres → Intelligence
  artificielle → onglet « MCP », désactivé par défaut) : Claude Desktop,
  Claude Code, Home Assistant, n8n… consultent et pilotent RustNVR avec les
  droits du jeton d'API utilisé — caméras, événements, captures et vignettes,
  enregistrements, stockage, signets ; selon le niveau choisi (lecture,
  action, administration), pause de la détection, positions PTZ, export
  d'extrait (un lien, jamais la vidéo), événement manuel, suppression
  d'événements en deux temps. Comptes, jetons, sauvegardes, mises à jour et
  caméras ne sont jamais accessibles. Les actions sont notées au journal
  d'activité (`mcp:<outil>`). Adresse `POST /api/v1/mcp` (Streamable HTTP,
  versions 2026-07-28 et antérieures), et `rustnvr mcp --url …` pour les
  clients en stdio (par SSH quand RustNVR tourne sur un serveur ; il
  avertit si le jeton passerait en clair). Les caméras sont données sans
  adresse, URL ni utilisateur ; toucher aux masques de confidentialité ou
  couper les notifications demande une confirmation. Prévu pour le réseau
  local ou un VPN (pas d'OAuth).
  Voir docs/AI.md. Proposé et écrit par gogui63 (PR GitHub #41).
- **Événement manuel par l'API** : `POST /api/v1/cameras/{id}/events`,
  comme la commande MQTT `event/create`.
- **Interface en danois**, traduite par Bent (SirBlondieDK, issue #38) :
  Paramètres → Général → Langue → « Dansk ».
- **Capteurs « Véhicule » et « Animal » dans Home Assistant** (avec l'IA),
  comme le capteur « Personne » : `ON` quand une voiture, un camion, un bus,
  une moto, un vélo… (ou un chien, un chat, un oiseau…) est reconnu pendant
  le mouvement, `OFF` à sa fin. Sujets MQTT `rustnvr/<caméra>/vehicle` et
  `…/animal`, annoncés par la découverte automatique. Demande de gogui63
  (issue #27).
- **Clips vidéo des événements pour Home Assistant et les webhooks**
  (Paramètres → MQTT → « Clips des événements », désactivé par défaut) : à la
  fin de chaque événement, une fois son enregistrement écrit, RustNVR en fait
  un MP4 (secondes avant et après, durée, taille et définition au choix,
  masques de confidentialité compris, gardé 7 jours par défaut). Son adresse
  arrive dans Home Assistant (capteurs « Clip en cours » et « Dernier clip »,
  dont l'état est l'heure de l'événement et l'attribut `clip_url` l'adresse ;
  sujet MQTT `rustnvr/<caméra>/clip`) et aux webhooks JSON qui cochent
  « Clip prêt » (`clip_url`) : de quoi recevoir la vidéo sur son téléphone.
  L'adresse s'ouvre sans compte mais est impossible à deviner. Demande de
  gogui63 (issue #28).
- **Time-lapses au choix** (onglet Détection, « Ajouter un time-lapse »,
  4 par caméra) en plus du time-lapse quotidien : une image toutes les X
  secondes, minutes ou heures entre deux heures (même à cheval sur minuit,
  21:00 → 07:00), une image par jour à la même heure (saisons, chantier),
  seulement les moments avec un événement, ou la journée complète de minuit
  à minuit ; une vidéo par jour, semaine, mois, trimestre, semestre ou
  année, avec la définition, la vitesse et la durée de conservation au
  choix, et une estimation de la place prise. Pour une caméra qui
  n'enregistre que sur mouvement, l'éditeur prévient que la vidéo sautera
  les heures sans enregistrement, et la liste des vidéos donne la part des
  heures enregistrées. Tout se fait la nuit à
  partir des enregistrements, à basse priorité. Les vidéos se regardent dans
  l'onglet Enregistrements ; chaque vidéo prête est annoncée sur MQTT
  (`rustnvr/<caméra>/timelapse`) et aux webhooks JSON (« Time-lapse prêt »),
  avec un lien sans compte quand les clips des événements sont activés.
  « Préparer… » (onglet Enregistrements) fait aussi un time-lapse tout de
  suite pour un jour choisi : le quotidien, un de ceux enregistrés, ou un
  « Sur mesure » réglé sur le moment (rangé dans « À la demande », gardé
  30 jours), avec son avancement en pourcentage. Images et vidéos sont
  rangées avec les enregistrements de la caméra (sur le NAS s'ils y sont) ;
  une vidéo refaite remplace l'ancienne, même sur un autre stockage.
  Demande de gogui63 (issue #24).
- **Événement manuel avec un début et une fin** : `ON` envoyé sur
  `rustnvr/<caméra>/event/create` ouvre un événement (et l'enregistrement
  d'une caméra « sur mouvement ») jusqu'au `OFF`, une heure au plus. Pour une
  caméra qui détecte elle-même les personnes et prévient Home Assistant :
  une automatisation suffit à faire enregistrer RustNVR le temps de la
  détection. `PRESS` et un nombre de secondes marchent comme avant. Demande
  du forum HACF.
- **Entité « Dernier time-lapse » dans Home Assistant** : la dernière vidéo
  de time-lapse prête de la caméra, avec ses adresses en attributs. Le
  time-lapse quotidien est maintenant annoncé lui aussi, sur MQTT
  (`rustnvr/<caméra>/timelapse`, règle « Quotidien ») et aux webhooks
  « Time-lapse prêt ».
- **Supprimer plusieurs événements d'un coup** : page Événements,
  « Supprimer des événements… » ouvre une fenêtre avec ses propres filtres
  (caméra, période — dont « plus vieux que 7 / 30 jours » —, type, zone,
  objets reconnus), pré-remplis avec ceux de la page, et le nombre
  d'événements qui partiront, recalculé à chaque changement. Avec l'IA, le
  type « Mouvement sans détection IA », choisi d'office, vide le bruit
  (ombres, pluie) sans perdre les passages de personnes. Tout part en une fois, sans
  limite de nombre, après un second clic ; ceux en cours et les vidéos
  restent. Demande d'Anthony86 sur HACF.
- **Ne garder que les vidéos où l'IA a reconnu quelque chose** (au choix,
  par caméra) : onglet Détection, sous « Seulement si l'IA reconnaît un
  objet », la case « Effacer aussi la vidéo de ces mouvements » efface, pour
  une caméra qui enregistre sur mouvement, la vidéo des mouvements où l'IA
  n'a vu ni personne, ni véhicule, ni animal. Une vidéo partagée avec un
  autre événement ou dans une période protégée reste. Demande du forum
  HACF.
- **Supprimer plusieurs images d'un coup** : page Images, « Supprimer des
  images… » ouvre la même fenêtre (caméra, période, type, objets) avec le
  nombre d'images et la place qu'elles prennent. Le type « Sans détection
  IA », choisi d'office, efface les images où l'IA n'a rien retenu ; les
  événements et les vidéos restent.
- **Interface traduisible dans d'autres langues** : le code ne contient plus
  de mots, chaque texte a une clé et les langues sont des fichiers
  `web/src/locales/<code>.json` : `en.json` sert de référence et de secours,
  seul compilé dans l'interface ; `fr.json`, complet, et les autres sont
  installés comme de simples fichiers dans le dossier `lang` de l'interface,
  et chacun donne le nom de sa langue. Sans choix, le navigateur prend sa
  propre langue si elle existe, l'anglais sinon. Une langue peut aussi venir de
  `<dossier de config.toml>/lang/<code>.json`, lu par RustNVR : pour
  essayer une traduction sans attendre une version, ou changer quelques
  mots du français ou de l'anglais. Paramètres → Général → Langue liste les
  langues avec leur part traduite ; un texte non traduit reste en anglais.
  Un traducteur n'a qu'à remplir un fichier, depuis son navigateur sur
  GitHub (guide dans `web/src/locales/README.md`). Les messages du serveur
  et les noms des entités Home Assistant restent en français. Proposition
  de SirBlondieDK, qui offre une traduction en danois (issue #38).

### Améliorations
- **Page Caméras : le nom de chaque caméra se voit comme un lien** (en
  couleur, avec « › ») vers sa page (réglages, détection, time-lapses,
  enregistrements) ; sur téléphone, toute la carte de la caméra l'ouvre
  (gogui63 sur Discord). Le mot « aucun » (pas de sous-flux) y est aussi
  traduit maintenant.
- **Cocher des événements pour les supprimer ensemble** : page Événements,
  « Sélectionner » (administrateur) met une case sur chaque événement ; un
  clic coche au lieu d'ouvrir, un trajet se coche en entier, « Tout
  sélectionner » prend ceux affichés. « Supprimer la sélection » les
  supprime en une fois après confirmation (1000 au plus) ; ceux en cours ne
  se cochent pas, les vidéos restent. Demandé par le mainteneur.
- **L'IA voit les petits animaux de loin** : quand ce qui bouge est petit
  (un chat au fond du jardin, une dizaine de pixels une fois l'image
  réduite pour le modèle) et qu'aucun objet reconnu sur l'image entière ne
  le recouvre, elle regarde à nouveau un carré autour de ce mouvement, pris
  dans le flux principal en pleine définition. Les cadres trouvés sont
  replacés sur l'image entière ; une voiture garée ailleurs dans l'image
  n'empêche plus ce second regard. La zone du mouvement ne tient compte que
  des groupes de pixels changés : les points isolés (bruit de l'image,
  feuilles) et l'horloge de la caméra sont laissés de côté. Activé par défaut (Paramètres → Intelligence
  artificielle, « Regarder de plus près ce qui bouge peu », `ai.zoom`) ;
  une analyse de plus seulement dans ce cas. Signalé par gogui63 pendant la
  bêta.
- **Page Événements : le nom de l'objet reconnu en titre** : un événement
  où l'IA a reconnu quelque chose s'appelle « Voiture », « Personne »…
  au lieu de « Mouvement » (le score reste dessous). Et la page garde la
  caméra, la période et les types cochés d'une visite à l'autre, dans ce
  navigateur. Suggéré par gogui63 pendant la bêta.
- **Direct sur iPhone** (iOS 17.1 et plus) : le direct utilise « Managed
  Media Source », la variante d'Apple de Media Source Extensions, quand le
  navigateur n'a pas la version classique, au lieu d'afficher « Direct
  impossible ». Rien ne change côté serveur. Marche dans Safari et dans
  l'app Home Assistant. Signalé et essayé par Zeroth25 (issue #39).
- **Clips des événements plus vite prêts** : quand la caméra n'enregistre
  plus (caméra « sur mouvement » à la fin de l'événement, caméra en pause),
  le clip est fait aussitôt au lieu d'attendre jusqu'à une minute.
- **Un dossier de stockage refusé dit pourquoi** : en ajoutant un point de
  stockage, le message dit si le dossier n'existe pas, si le compte de
  RustNVR (son uid) n'a pas le droit d'y écrire (droits du dossier ou
  options du partage réseau), si le disque est en lecture seule ou plein.
- **IA plus lente sans ONNX Runtime signalée** : quand l'IA intégrée tourne
  sur tract (ONNX Runtime introuvable, par exemple après une compilation
  à la main),
  Paramètres → IA le dit et indique comment l'installer.
- **Liste des enregistrements d'une caméra plus courte** : l'onglet
  Enregistrements montre les 10 plus récents du jour, « Afficher les N
  autres » déplie le reste ; les time-lapses, juste en dessous, restent en
  vue.
- **Masques de confidentialité en polygone** : onglet Détection, bouton
  « Polygone », cliquer les coins puis « Terminer » ; chaque coin se fait
  ensuite glisser pour ajuster le masque (les coins des rectangles aussi,
  pour les redimensionner). Le masque suit une
  fenêtre en biais, un toit ou un bout de rue au lieu d'un grand rectangle.
  Il est noirci partout comme les rectangles (direct, relecture, vignettes,
  captures, clips, exports, time-lapse) par fines bandes qui le recouvrent
  toujours entièrement ; la détection et l'IA suivent le vrai polygone. Les
  masques rectangulaires existants ne changent pas.
- **Une webcam USB qui ne démarre pas dit toujours pourquoi** : le message
  « FFmpeg s'est arrêté » perdait parfois la raison donnée par FFmpeg
  (périphérique absent, format refusé) quand celui-ci s'arrêtait aussitôt.

### Corrections
- **Caméra H.265 coupée par un paquet mal formé** : une source qui envoyait
  de temps en temps un paquet à l'en-tête invalide (erreur
  `zero temporal_id_plus1 in NAL header`) voyait sa connexion fermée, puis
  attendait de plus en plus longtemps avant de revenir. Ce paquet est
  maintenant ignoré comme un paquet perdu : l'image en cours est écartée,
  l'enregistrement reprend à l'image clé suivante, la connexion reste
  ouverte. Signalé par Zeroth25 (issue #39).
- **Cases « Personne », « Véhicule », « Animal » grisées après avoir activé
  l'IA** : la page Événements ne les rendait cochables qu'après un
  rafraîchissement ; elles le deviennent dès l'enregistrement des réglages
  de l'IA. Signalé par gogui63 pendant la bêta.
- **Faux mouvements toutes les heures, au démarrage et à l'arrêt** (depuis
  la 2026.12.01, caméras H.265) : chaque fois que RustNVR lançait le
  programme de détection d'une caméra (toutes les heures, au démarrage, à
  la reprise après une pause), la première image clé était perdue et les
  images suivantes, jusqu'à la prochaine image clé, sortaient abîmées. De
  jour, cela faisait un mouvement, donc un événement, un clip et une
  notification. Corrigé : la première image est gardée. À l'arrêt, la
  détection n'est plus relancée inutilement.
- **Direct converti en H.264 sur la carte graphique** : pour les caméras
  H.265, la conversion sur la puce graphique échouait pour la même raison
  et repassait sur le processeur ; le direct converti pouvait commencer
  par quelques secondes d'image abîmée (H.265) ou attendre l'image clé
  suivante (H.264). La puce graphique décode à nouveau ces caméras.
- **Google Coral refusé (« accès refusé ») dans une installation Debian ou
  Proxmox sans carte graphique** : le service systemd cachait les
  périphériques du Coral (`PrivateDevices=yes`). L'installation et les
  mises à jour donnent maintenant l'accès au service quand un Coral est
  branché (USB ou PCIe), ou quand le conteneur a reçu le bus USB par
  `rustnvr-lxc.sh --coral`. Sur une installation existante, la mise à jour
  vers cette version est encore faite par l'ancien script et ne le pose
  pas : un second `rustnvr-update` juste après l'applique. Signalé par
  nZAngel sur le forum HACF.
- **Une mise à jour applique tout de suite les corrections de
  l'installation** : `rustnvr-update` passe la main au `install.sh` de
  l'archive téléchargée quand il est différent du sien. Avant, c'était le
  script de la version précédente qui installait, et une correction de
  l'installation (droits du service, périphériques…) n'arrivait qu'à la
  mise à jour suivante. Vaut pour les mises à jour lancées depuis cette
  version (ligne de commande ou interface).
- **Fiche d'une caméra, onglet Configuration** : dans l'interface en
  anglais, l'identifiant de la caméra (celui des adresses de republication
  RTSP) était appelé « Username ». Il s'appelle maintenant « Identifiant
  technique » / « Technical identifier », comme dans le formulaire de la
  caméra. Signalé par l'issue #37.
- **Supprimer un point de stockage** (Paramètres → Stockage) : la carte
  affichait « Caméras : aucune », mais la suppression était refusée
  (« utilisé par … ») quand une caméra qui n'enregistre pas le nommait
  encore. Ces caméras perdent maintenant ce nom, et reprennent le point de
  stockage par défaut quand leur enregistrement est réactivé ; les caméras
  qui enregistrent dessus bloquent toujours la suppression.

### Sécurité et maintenance
- **Installation Debian / Proxmox : plus de passage vers root depuis le
  compte `rustnvr`** (trouvé et corrigé par cddu33, PR GitHub #40).
  `install.sh`, lancé en root aussi pour les mises à jour demandées depuis
  l'interface, faisait confiance à des fichiers de `/etc/rustnvr`, un dossier
  que le compte `rustnvr` peut modifier. Quelqu'un capable d'exécuter du code
  sous ce compte (une faille de RustNVR ou de FFmpeg) pouvait devenir root.
  Maintenant :
  - `rustnvr.env` est lu comme systemd le lit (`NOM=valeur`), sans rien
    exécuter ;
  - le serveur des mises à jour est gardé dans
    `/var/lib/rustnvr-update/update.conf`, un dossier de root (l'ancien
    `/etc/rustnvr/update.conf` n'est repris que s'il appartient encore à
    root) ;
  - aucune opération de root ne suit plus un lien symbolique posé à la place
    de `config.toml` ou d'un dossier, et la configuration est vérifiée sous
    le compte `rustnvr`. Un dossier d'enregistrements qui est un lien (vers
    un autre disque) reste accepté.

  La mise à jour qui apporte cette correction passe encore une dernière fois
  par l'ancien `rustnvr-update`.
- Bibliothèques mises à jour (Rust et interface).
- **Conteneur Docker durci** : `compose.yaml` retire au conteneur tous les
  droits spéciaux de Linux (`cap_drop: ALL`) et lui interdit d'en gagner
  (`no-new-privileges`) ; RustNVR n'en a pas besoin. Le système de l'image
  est aussi en lecture seule (`read_only`, `/tmp` en mémoire) : RustNVR
  n'écrit que dans `/config` et `/data`. Reprenez ces lignes si vous avez
  votre propre fichier Compose.
- **Mots de passe chiffrés sur le disque** (au choix) : avec une clé donnée
  par la variable d'environnement `RUSTNVR_SECRET_KEY` (16 caractères au
  moins) ou un fichier (`RUSTNVR_SECRET_KEY_FILE`, un secret Docker), les
  mots de passe, jetons et phrases secrètes des fichiers écrits par
  l'interface (`*.ui.toml`) sont chiffrés ; ceux déjà là le sont au
  démarrage suivant. Une copie du dossier de configuration ne contient plus
  aucun mot de passe en clair. Sans clé, rien ne change. Les sauvegardes
  les gardent en clair dans leur propre chiffrement, pour se restaurer
  partout.
- Guide pour contribuer (`CONTRIBUTING.md`), code de conduite et formulaires
  d'issue (bug, idée) sur GitHub.

## 2026.12.01 (2026-12-09)

### Nouveautés
- **Redémarrer ou arrêter RustNVR depuis l'interface** : Paramètres →
  Système (administrateurs). Les enregistrements en cours se terminent
  proprement ; systemd ou Docker relance RustNVR après un redémarrage.
  « Arrêter » n'est proposé que hors Docker (le conteneur repartirait) ; dans
  Home Assistant, l'app se gère depuis Home Assistant.
- **Moins de faux mouvements la nuit**, deux cases dans l'onglet Détection
  de chaque caméra :
  - « **Ignorer les petites taches** (pluie, neige, insectes, feuilles) » :
    seuls comptent les changements d'un seul tenant assez grands ; sur une
    vraie nuit, le tas de branches du jardin ne déclenche plus, une
    personne qui passe toujours ;
  - « **Seulement si l'IA reconnaît un objet** » : un mouvement où l'IA ne
    voit rien (fil d'araignée devant l'objectif, insecte, ombre) ne fait
    ni notification ni événement ; l'enregistrement démarre quand même.
- **IA sur une carte NVIDIA (CUDA), en test** : Paramètres → Intelligence
  artificielle → Calcul → « Télécharger CUDA » (≈ 1,5 Go depuis les paquets
  de Microsoft et NVIDIA, rien n'est livré avec RustNVR) ; en
  « Automatique », la carte passe avant la puce Intel. Carte Turing ou plus
  récente, pilote 580 ou plus récent sur la machine (Docker : `gpus: all`).
  D'après la PR #22 de cddu33 ; ⚠ pas encore essayé sur une vraie carte.
- **Plaques dans « Rejouer l'IA »** : avec « Lire les plaques », le rejeu
  lit aussi la plaque des véhicules trouvés (« Voiture 64 % (AB123CD) »), sur
  l'image gardée (flux secondaire : moins de plaques lues qu'en direct).
- **Masquer une caméra de la vue d'ensemble** (bouton « œil » à côté de la
  poignée de chaque vignette, administrateurs), par exemple le second
  objectif d'une Reolink TrackMix qui ne fait que zoomer : le choix vaut
  pour tous les appareils, la caméra continue d'enregistrer et reste dans
  Lecture, Vidéos, Événements, les notifications et le mur d'écrans. Un lien
  en bas de l'accueil les réaffiche (demandé par alju sur HACF).
- **Ce que l'IA voit, à côté de « REC »** : pendant un mouvement, un petit
  personnage, une voiture, un chien, un chat… sur la vignette et la page de
  la caméra, dès que l'IA reconnaît cet objet.
- **Nombre de personnes dans Home Assistant** : un capteur « Personnes » par
  caméra (`<préfixe>/<caméra>/person_count`), le nombre de personnes vues
  pendant le mouvement en cours.
- **Trajets à plus de deux caméras même quand la caméra du milieu ne
  reconnaît personne** : un simple mouvement sur elle, dans les délais des
  flèches, relie les deux caméras où la personne a été vue (Sonnette →
  Garage → Jardin).

### Changements
- **Apps Home Assistant** : l'ancienne copie de « RustNVR Proxy » n'est plus
  dans ce dépôt. Si vous aviez ajouté `https://github.com/Guiyomee/RustNVR`
  au magasin d'apps de Home Assistant, remplacez-le par
  `https://github.com/Guiyomee/RustNVR-HomeAssistant`, qui contient « RustNVR »
  et « RustNVR Proxy » (la version 1.2.0 le signalait déjà).

### Corrections
- **Sécurité : serde_json 1.0.157** (lecture du JSON) : corrige deux failles
  publiées le 06/12 (RUSTSEC-2026-0649 et RUSTSEC-2026-0650 : un JSON
  très imbriqué pouvait faire déborder la pile et arrêter RustNVR).
- **Vidéo des trajets avec une caméra qui annonce un micro sans son** :
  quand une caméra (ici un EZVIZ) déclare une piste son mais n'envoie
  jamais de son, la vidéo d'un trajet qui passait aussi par une caméra avec
  du son attendait ce son en gardant toutes les images en mémoire (1,5 Go
  en quelques secondes) et était arrêtée faute de mémoire : la notification
  partait sans vidéo, et l'export d'un trajet pouvait échouer de même.
  Cette caméra est maintenant traitée comme sans son (silence).
- **La détection de mouvement ne grossit plus avec le temps** : le FFmpeg
  qui lit l'image de chaque caméra gardait un peu de mémoire pour chaque
  image lue (≈ 2,7 Mo par heure et par caméra : 18 Mo au départ, 72 Mo
  après 20 h). Il est désormais remplacé par un neuf toutes les heures, sur
  une image clé, sans trou dans la détection ni réapprentissage du fond.
- **≈ 100 Mo de mémoire en moins avec l'IA sur la puce Intel ou une carte
  NVIDIA** : ONNX Runtime gardait une seconde copie des poids du modèle,
  préparée pour ses propres calculs sur le processeur, qui ne servait pas
  quand la puce fait le travail (YOLOX-m avec OpenVINO : 417 → 313 Mo,
  même vitesse).
- **Une caméra en pause n'est plus « hors ligne »** : la barre du haut
  passait à « Dégradé · 3 / 5 caméras » dès qu'on mettait une caméra en
  pause ; elle dit maintenant « Opérationnel · 3 / 3 caméras · 2 en pause »,
  et « Dégradé » reste pour les vraies pannes. Dans Caméras, son
  enregistrement dit « En pause » au lieu de « Interrompu ».
- **Le stockage ne parcourt plus tout le NAS chaque minute** : la barre du
  haut demande les chiffres du stockage toutes les minutes, et le serveur
  mesurait alors chaque fichier vidéo (≈ 5 s pour 90 000 fichiers sur un
  NAS, disques réveillés) ; il les lit maintenant dans l'index des
  enregistrements. Sans base de données, les chiffres sont gardés 5 min.
- **Trajets : une caméra supprimée ne bloque plus la page** : les flèches
  vers une caméra supprimée faisaient refuser chaque enregistrement des
  trajets (« caméra inconnue ») ; elles ne sont plus affichées.
- **Stockage : « plein dans N j » tient compte de la conservation** : un
  disque dont la conservation libère la place au rythme où il se remplit est
  dit « stable » au lieu d'annoncer une date (le NAS gardé 20 jours affichait
  « plein dans ≈ 9 j ») ; un disque où aucune caméra n'enregistre n'a plus
  d'estimation.
- **Export et protection, jours de changement d'heure** : la fin d'un
  extrait est bornée à 23:59:59 du jour choisi, même les jours de 23 ou
  25 heures.
- **Son dans un format non pris en charge : le journal le dit** : quand
  « Enregistrer le son » est coché mais que la caméra envoie son son dans un
  format que RustNVR n'enregistre pas encore (G.726, ADPCM… sur certaines
  V380), le journal nomme ce format au lieu de faire comme si la caméra
  n'avait pas de son ; la vidéo s'enregistre toujours, sans le son.
- **« Analyser de nouveau » garde le seuil de l'image** : le rejeu de l'IA
  sur une image gardée appliquait le seuil de confiance de l'heure du rejeu,
  et le seuil de nuit dès que la vision de nuit de la caméra n'était pas
  connue ; une voiture vue à 51 % de nuit par une caméra filmant en couleur
  pouvait disparaître au rejeu. Il prend maintenant l'heure de l'image et
  l'état de la vision de nuit noté avec elle (images gardées à partir de
  cette version ; les plus anciennes suivent les heures de nuit).
- **Enregistrement continu malgré un NVR qui recule son horloge** : quand
  l'horodatage d'une image recule un peu (2 s au plus), comme le font
  certains NVR Dahua qui relaient une caméra d'une autre marque, l'image est
  recalée au lieu de couper le fichier ; avant, jusqu'à 2 s de vidéo étaient
  perdues à chaque fois. Un recul plus grand coupe toujours le fichier, et
  le journal donne maintenant sa valeur (`step_ms`).
- **Direct H.265 converti sur la puce graphique** : il ne repasse plus sur
  le processeur au démarrage (« Could not find ref with POC 0 ») ; les images
  qui renvoient avant le point de départ sont laissées de côté. Et quand la
  puce n'arrive vraiment pas à décoder un flux H.265, c'est le processeur
  qui décode et la puce qui garde l'encodage, la partie lourde ; avant, toute
  la conversion repartait sur le processeur.
- **Zones de détection, lignes de passage et masques sur toute l'image** :
  sur une caméra qui n'est pas en 16:9 (double objectif très large comme la
  Reolink Duo 2V, sonnette en 4:3), l'éditeur coupait les côtés ou le haut
  et le bas de l'image. Il montre maintenant l'image entière. Les zones déjà
  dessinées sur ces caméras apparaissent là où la détection les a toujours
  appliquées : un coup d'œil pour les vérifier.
- **Son du direct** : le bouton du son marche aussi sur le mur d'images et
  les vignettes de l'accueil ; avant, il ramenait au mur ou ouvrait la
  caméra au lieu d'activer le son. Le bouton est aussi plus grand, plus
  facile à toucher sur une tablette.
- **Refus d'un reverse proxy** : quand un proxy ou un pare-feu placé devant
  RustNVR refuse une requête (souvent une suppression, méthode DELETE),
  l'interface le dit au lieu d'un simple « Erreur HTTP 403 ».
- **Retours des testeurs de la bêta** :
  - **Accueil** : quand toutes les caméras sont masquées (une seule caméra
    masquée, par exemple), l'accueil le dit et propose de les afficher, au
    lieu de « Aucune caméra activée » ; le bouton « N caméras masquées » est
    maintenant dans la barre au-dessus des vignettes, bien visible ;
  - **Statistiques** : recliquer sur la période déjà choisie ne laisse plus
    le graphique sur « Chargement… ».
- **Recherche de caméras** : quand ONVIF refuse le mot de passe (fréquent
  sur les enregistreurs Dahua, où ONVIF a ses propres comptes), les adresses
  RTSP habituelles sont quand même essayées ; les sonnettes Doorbird sont
  reconnues (`/mpeg/media.amp`). D'après un retour du forum HACF.
- **RustNVR ne s'arrête plus par manque de mémoire après un trajet** : la
  vidéo d'un trajet (notification, export) ouvrait toutes ses caméras dans
  un seul FFmpeg, qui gardait en mémoire les images des suivantes (jusqu'à
  1,7 Go, tué dans un conteneur de 2 Go) ; chaque caméra est maintenant
  convertie seule, puis les morceaux sont recollés (≈ 220 Mo au plus). Et
  si le système tue un FFmpeg (clip, time-lapse, conversion), seul ce
  travail échoue : le service ne s'arrête plus en entier (`OOMPolicy=continue`).
- **Lecture : choisir une date** affiche de nouveau la vidéo du jour (le
  dernier enregistrement de la journée) ; il fallait passer par un
  événement.
- **Lecture accélérée (×4, ×8)** : la vidéo ne revient plus en arrière
  par à-coups et l'heure affichée suit l'image ; les autres caméras d'une
  lecture côte à côte ne sont plus recalées sans arrêt.
- **Sécurité** : un compte limité à certaines caméras ne voit plus les
  identifiants des autres dans l'ordre des caméras et le mur d'écrans ;
  bibliothèques mises à jour (`curve25519-dalek` 5.1.0 pour les envois
  SFTP, RUSTSEC-2026-0620 ; `ruzstd` 0.9.1 pour le pilote Intel,
  RUSTSEC-2026-0344 ; `vite` 8.4, `lucide-react` 1.85).
- **Accents dans les noms de positions PTZ** : une caméra qui renvoie
  « entrÃ©e » au lieu d'« entrée » (EZVIZ, Reolink TrackMix : elle lit nos
  caractères comme du Latin-1) s'affiche de nouveau correctement (signalé
  par alju sur HACF).
- **Événements** : la carte d'un événement avec une plaque lue ne déborde
  plus sur la suivante ; la plaque et son propriétaire ont leur propre ligne
  (issue #23, merci à jyvern).

## 2026.11.12 (2026-11-28)

### Nouveautés
- **IA sur Google Coral** (Edge TPU, clé USB ou carte PCIe / M.2), sans
  CodeProject.AI ni autre programme — contribution de **cddu33** : nouveau
  fournisseur « Google Coral » dans Paramètres → Intelligence artificielle,
  avec le modèle SSDLite MobileDet de Frigate à télécharger (empreinte
  vérifiée), les Coral vus par RustNVR et s'il a le droit de les ouvrir.
  TensorFlow Lite 2.17.1 et libedgetpu sont livrés dans l'archive Debian /
  Proxmox et l'image Docker, qui contient aussi maintenant ONNX Runtime
  (2 à 4 fois plus rapide que tract). Un Coral débranché est rouvert tout
  seul une fois rebranché. Proxmox : `rustnvr-lxc.sh --coral` le transmet au
  conteneur. Voir docs/AI.md. **Depuis une version précédente, lancez
  `rustnvr-update` deux fois** : la première fois, c'est l'ancien script de
  mise à jour qui tourne, et il ne connaît pas encore les bibliothèques du
  Coral.
- **Reconnaissance d'objets sur la puce graphique Intel** (OpenVINO) :
  Paramètres → Intelligence artificielle → « Calcul ». Sur un processeur
  Intel de 6e génération ou plus (mini-PC, NUC, N100…), l'IA intégrée va
  deux fois plus vite environ et laisse le processeur libre (YOLOX-m :
  180 ms au lieu de 446 ms sur une puce HD 530). Un bouton télécharge
  OpenVINO et, si la machine ne l'a pas, le pilote de calcul d'Intel, dans le
  dossier de données : rien à installer, y compris sous Debian 13 et dans
  Docker. Il faut que RustNVR voie la puce (`/dev/dri`) ; sinon, le calcul
  reste sur le processeur. Réglage « Calcul » : **Automatique** par défaut (la puce dès
  qu'elle est prête, idée reprise de cddu33), ou « Processeur seulement ».
  Une nouvelle version de RustNVR propose la mise à jour d'OpenVINO et du
  pilote quand elle en fixe de plus récents.

- **Statistiques** (Paramètres → Statistiques) : ce que consomment RustNVR
  et chaque caméra sur la dernière heure, les dernières 24 heures ou les
  7 derniers jours — processeur, mémoire, puce graphique, débit reçu,
  analyses d'IA — avec la moyenne, le **pic** et son heure. Pratique pour
  voir quelle caméra coûte le plus, ou ce que change un réglage.

### Changements
- CodeProject.AI et DeepStack restent pris en charge mais sont signalés
  comme plus mis à jour (depuis décembre 2024 et 2022) ; pour une puce
  Intel, la reconnaissance intégrée est conseillée.
- Un téléchargement (modèle, OpenVINO) qui ne trouve pas le serveur est
  réessayé une fois, quelques secondes plus tard.
- **Puce graphique perdue puis retrouvée sans redémarrer** : la
  reconnaissance passe d'elle-même sur le processeur quand la puce Intel ne
  répond plus, et y revient quand elle répond de nouveau (essai toutes les
  10 min) ; une carte donnée à RustNVR après son démarrage sert aux
  conversions vidéo sans redémarrage.

## 2026.11.11 (2026-11-28)

### Nouveautés
- **ARM 64 bits** (Raspberry Pi 4 et 5, autres cartes ARM) : une archive
  `linux-aarch64` pour Debian et Raspberry Pi OS (même `install.sh`), une
  image Docker pour arm64 en plus d'amd64, et le script Proxmox sur un hôte
  ARM.
- **Page Vidéos** : les enregistrements d'une caméra jour par jour, en
  vignettes (durée, taille, nombre d'événements, cadenas si protégés), à
  regarder en grand ou à ouvrir dans Lecture.
- **Supprimer à la main** (administrateurs, avec confirmation) : une
  corbeille sur chaque vignette au survol, dans Vidéos, Images et
  Événements, et « Supprimer » (touche Suppr) dans la vidéo ou l'image
  ouverte. Supprimer un événement garde sa vidéo. Les périodes protégées ne
  se suppriment pas.
- **Lecture des plaques d'immatriculation** (facultative, Paramètres →
  Intelligence artificielle) : quand une voiture, un camion, un bus ou une
  moto est reconnu, RustNVR lit sa plaque sur une image du flux principal,
  avec deux petits modèles à télécharger (licence MIT). La plaque s'affiche
  dans l'événement, part dans MQTT et les webhooks (`{plaque}`), et se
  cherche dans Événements → « Plaque ». Une plaque n'est gardée que si elle
  est lue avec une grande confiance. **Plaques connues** : une plaque peut
  porter un nom (« Voiture de Paul »), affiché avec elle dans l'événement,
  MQTT (`plate_owner`) et les notifications.
- **App Home Assistant « RustNVR »** : RustNVR tourne directement dans Home
  Assistant OS (x86-64), interface dans la barre latérale, enregistrements
  dans `/media/rustnvr`, MQTT branché tout seul sur Mosquitto (ou sur un
  autre broker, dans l'onglet Configuration de l'app).
- **Les apps Home Assistant ont leur propre dépôt**,
  [RustNVR-HomeAssistant](https://github.com/Guiyomee/RustNVR-HomeAssistant) :
  « RustNVR » et « RustNVR Proxy ». Pour le Proxy déjà installé : ajoutez ce
  dépôt, installez « RustNVR Proxy » depuis lui avec les mêmes options, puis
  désinstallez l'ancienne (sa version 1.2.0 le rappelle).

### Améliorations
- **Nouvelle apparence** « salle de contrôle » : fonds presque noirs,
  barre latérale en rail d'icônes, barre du haut avec l'heure, l'état en
  pastille et les mesures ; boutons, sélection et liens dans le cuivre du
  logo. Vue d'ensemble réorganisée : caméras en grandes vignettes (nom et
  badges sur l'image, cadre jaune pendant un mouvement) et activité 24 h à
  gauche, événements avec filtres (personne, véhicule, animal, mouvement)
  et stockage à droite.
- **Couleur au choix** (Paramètres → Général → Couleur) : six couleurs ou
  une couleur libre, retenue par chaque navigateur et ajustée au thème pour
  rester lisible.
- **Sur téléphone** : barre de navigation en bas (Accueil, Événements,
  Lecture, Plus pour le reste) ; la vue d'ensemble montre une caméra en
  grand en direct et les autres en petites images (touchez-en une pour
  l'afficher en grand), puis les événements du jour.
- **Page Lecture réorganisée** : jour, caméras et boutons (Signet,
  Protéger, Exporter MP4) sur une ligne ; à côté des vidéos, la liste des
  événements de la période affichée (un clic fait partir toutes les
  caméras 5 s avant) ; « Événement suivant » au lieu des segments ; zoom
  jusqu'à 10 min ; sur téléphone, vidéos sur deux colonnes.
- Bibliothèques à jour (jiff 1.0, russh-sftp 4, qrcode 0.15, sqlx 0.9.1…).

### Corrections
- **Image masquée par une main reconnue** : la lumière qui passe entre les
  doigts rendait l'image floue mais pas uniforme, et l'alerte « image
  masquée » ne venait jamais. RustNVR regarde maintenant aussi le détail de
  l'image (la différence entre pixels voisins), qui s'effondre d'un coup.
- **Le son revient tout seul** quand une caméra s'est connectée sans piste
  son (caméras EZVIZ qui sortent de veille après RustNVR) : RustNVR vérifie
  de temps en temps, sans couper l'enregistrement, si la caméra propose de
  nouveau le son, et se reconnecte dès qu'elle le fait.

### Sécurité
- Un jeton d'API en lecture seule voit les webhooks sans leurs secrets :
  l'adresse garde seulement son hôte (`https://discord.com/•••`) et le jeton
  ntfy ou Telegram est masqué.
- Le compteur d'échecs de connexion a une taille maximale : une avalanche
  de noms d'utilisateur inventés ne peut plus remplir la mémoire.
- Les réponses des serveurs extérieurs (webhooks, IA HTTP, vérification de
  mise à jour, caméras ONVIF) sont lues avec une taille maximale.

## 2026.11.10 (2026-11-20)

### Licence
- **RustNVR passe sous la licence PolyForm Noncommercial 1.0.0** (fichier
  `LICENSE`) : toujours gratuit pour tout usage non commercial (maison,
  homelab, associations, enseignement), mais un usage commercial (vente,
  service payant, entreprise, produit) demande l'accord de l'auteur. Les
  versions jusqu'à la 2026.11.09 restent sous MIT ou Apache 2.0.

### Nouveautés
- **Double authentification** : en plus du mot de passe, un code à 6
  chiffres d'une application d'authentification (Google Authenticator,
  Aegis, 2FAS…), activé par chaque compte dans Paramètres → Utilisateurs,
  avec 10 codes de secours. Un administrateur peut la retirer d'un compte
  (téléphone perdu), et `reset-password` aussi.
- **Jetons d'API** : un script, une tablette ou Home Assistant se connecte
  avec un jeton (en lecture seule ou complet) au lieu du mot de passe ; la
  liste montre leur dernière utilisation, on les révoque d'un clic.
- **Mise à jour en un clic** (Debian, Proxmox) : À propos → Mises à jour →
  « Mettre à jour vers … ». Un service séparé, en root, télécharge la version,
  vérifie son empreinte, l'installe et redémarre RustNVR ; la page se
  recharge toute seule. Ce service est installé par une mise à jour à la
  main faite avec le `rustnvr-update` de cette version ou d'une plus
  récente : depuis la 2026.11.09, il en faut donc une seconde, qui
  réinstalle la version en place (la commande exacte est affichée dans À
  propos). Sous Docker, les commandes à lancer restent affichées.
- **Bandeau « mis à jour »** : après une mise à jour (bouton, à la main ou
  Docker), un bandeau vert « RustNVR a été mis à jour : … → … » s'affiche
  une fois, avec un lien vers les nouveautés ; la cloche le note aussi.
- **Time-lapse quotidien** : une case par caméra (onglet Détection) ; chaque
  nuit, une vidéo d'environ 48 s de la veille (une image par minute, masques
  appliqués, 720p), gardée 30 jours à côté des enregistrements. Dans
  l'onglet Enregistrements de la caméra : lecture, téléchargement,
  « Préparer » pour un autre jour, l'avancement dans la liste (« En
  attente », « En préparation… 42 % » avec une barre), un bouton pour
  l'arrêter et un autre pour supprimer une vidéo faite.
- **Trajets entre caméras** (Paramètres → Trajets) : on indique quelle
  caméra peut suivre quelle autre (Sonnette → Entrée → Salon, avec un délai
  maximal). Quand l'IA reconnaît la même sorte d'objet sur une caméra puis
  sur la suivante (même si elle reconnaît la personne plus tard sur la
  première), les événements forment un seul trajet : une seule carte
  dans Événements, relue caméras côte à côte dans Lecture. Il faut l'IA.
  Au choix pour chaque notification (« Regrouper les trajets ») : la
  première caméra prévient, les suivantes se taisent, et un seul message
  résume le trajet à la fin, avec sa vidéo (les caméras à la suite, bandeau
  « caméra · heure », avec le son des caméras qui en ont) ; il part dès qu'une des caméras du trajet n'a pas
  ses notifications coupées. MQTT : `<préfixe>/journey`. Un bouton « Exporter »
  fait un seul MP4 du trajet.
- **Photo pleine résolution de la caméra** (au choix, onglet Détection) :
  l'image des événements (vignette, IA, notifications, images gardées) est
  demandée à la caméra elle-même par ONVIF, en pleine définition (1280 px,
  1920 px ou taille d'origine, au choix ; masques appliqués), au lieu d'une
  image du sous-flux. Si la
  caméra ne la donne pas en 3 s, l'image habituelle est prise. Un bouton
  « Essayer » montre la photo, sa taille et son temps. Il faut le port
  ONVIF de la caméra.
- **L'IA continue de regarder pendant un mouvement long** : pluie, vent ou
  phares peuvent faire durer un mouvement de longues minutes ; elle ne
  s'arrête plus après les premières images, mais en analyse une toutes les
  30 s tant qu'il dure (réglable : 30 s, 1 min ou plus du tout, Paramètres
  → Intelligence artificielle). Quelqu'un qui passe pendant ce temps est
  reconnu : alerte « personne » et trajet.
- **Image figée ou masquée** : une caméra qui envoie encore son flux mais
  dont l'image ne change plus depuis 5 min (caméra bloquée), ou devenue
  d'un coup uniforme depuis 1 min (objectif couvert, caméra masquée,
  lumière éteinte), est signalée comme une caméra hors ligne (notification
  « Caméra », badge sur la fiche), puis « rétablie ». La nuit qui tombe
  n'est pas signalée. Vu par la détection de mouvement, pendant qu'elle
  tourne ; une case par caméra pour s'en passer (onglet Détection).
- **IA en panne** : un nouveau type de notification prévient quand la
  reconnaissance d'objets échoue 3 fois de suite (serveur d'IA arrêté,
  modèle illisible), puis quand elle remarche ; Paramètres → Intelligence
  artificielle affiche aussi les échecs. À cocher dans chaque webhook.
- **Sauvegarde automatique** (Paramètres → Sauvegarde) : la sauvegarde
  chiffrée de la configuration, faite toute seule chaque jour, semaine…
  dans le dossier `.rustnvr-backups` du stockage choisi (le NAS de
  préférence), en gardant les dernières ; un bouton « Sauvegarder
  maintenant ». La phrase secrète est enregistrée sur le serveur.
- La sauvegarde de configuration garde aussi les flèches des trajets et
  les réglages du mur, et les réglages de la sauvegarde automatique.
- La base de données est migrée au premier démarrage : une version plus
  ancienne ne pourra plus la rouvrir.

### Corrections
- Time-lapse : avec FFmpeg 6.1 (Ubuntu 24.04), la vidéo d'une journée
  durait une vingtaine de minutes au lieu d'environ 48 s, chaque image
  répétée 30 fois. Le débit est maintenant fixé dans le filtre : 48 s avec
  FFmpeg 5.1, 6.1 et 7.1.

### Améliorations
- Sécurité : bibliothèque `url` mise à jour (2.5.9, RUSTSEC-2026-0592,
  dépassement de pile sur des adresses `blob:` imbriquées ; pas exploitable
  dans RustNVR, qui n'utilise pas la fonction concernée).
- **IA intégrée 2 à 4 fois plus rapide** : la reconnaissance d'objets tourne
  avec **ONNX Runtime** (bibliothèque officielle de Microsoft, livrée dans
  l'archive Debian / Proxmox) au lieu de tract, sur le même processeur et
  avec les mêmes résultats : YOLOX-m passe de 1,25 s à 0,31 s par image sur
  un i5-6500. Paramètres → IA indique le moteur (« CPU · ONNX Runtime »).
  Sans la bibliothèque (image Docker pour l'instant), rien ne change : tract
  reste utilisé. Elle prend les cœurs que RustNVR a le droit d'utiliser
  (limite d'un conteneur ou d'un LXC comprise : 0,8 s avec 2 cœurs, 0,3 s
  avec 4) ; `RUSTNVR_AI_THREADS` en fixe le nombre (par exemple pour laisser
  un cœur libre sur un Raspberry Pi).
- Le journal note chaque notification envoyée (webhook, type de message,
  titre, réponse du serveur), pas seulement les échecs : on peut vérifier
  après coup qu'une notification est bien partie. Jamais l'adresse du
  webhook.

## 2026.11.09 (2026-11-18)

### Nouveautés
- **Couper les notifications d'une caméra** sans toucher à son
  enregistrement : fiche de la caméra → Détection → « Envoyer les
  notifications de cette caméra », ou l'interrupteur « Notifications » de la
  caméra dans Home Assistant. Une automatisation peut ainsi couper le garage
  quand quelqu'un est à la maison et garder la sonnette. Les pannes sont
  toujours signalées.
- **Mur d'écrans** : toucher une caméra l'affiche seule, en grand et avec son
  son ; la toucher encore, Échap ou « retour » ramène au mur. Merci
  Warrior1300 pour l'idée !
- **Mur d'écrans, réglage général** : les caméras affichées, le nombre par
  ligne et l'agrandissement (bouton ⚙ du mur) sont maintenant gardés sur le
  serveur et valent pour tous les écrans, le panneau Home Assistant compris.
  Un administrateur les change ; une adresse avec ses propres réglages (favori
  d'une tablette) les garde pour cet écran. La base de données est migrée au
  premier démarrage : une version plus ancienne ne pourra plus la rouvrir.
- **Page d'accueil au choix** (Paramètres → Général) : un navigateur peut
  ouvrir RustNVR directement sur le mur d'écrans, les événements, les images
  ou la lecture, par exemple pour un écran réservé au mur. Le choix est
  gardé par ce navigateur ; le menu « Vue d'ensemble » y mène toujours.
- **App Home Assistant « RustNVR Proxy » 1.1.0** (publiée à part le
  2026-11-17, elle marche avec la 2026.11.08) : option `page` pour la
  page ouverte par le panneau, et panneau visible aussi par les comptes Home
  Assistant qui ne sont pas administrateurs. L'app ne l'ouvre que si RustNVR
  demande une connexion : chacun a les droits de son compte RustNVR (par
  exemple « lecteur »). Option `users` pour n'autoriser que certains comptes.
  **Si RustNVR n'a aucun compte**, le panneau reste fermé après la mise à
  jour de l'app, le temps d'en créer un.

### Corrections
- **Page Stockage** : la carte « Disque des enregistrements » montrait le
  disque du dossier local même quand les caméras enregistrent sur un NAS
  par défaut (par exemple 643 Go de vidéos sur un disque de 7,8 Go). Elle
  montre maintenant le point de stockage par défaut, comme la vue
  d'ensemble : son disque, ses vidéos et son autonomie.
- **TP-Link Tapo C200 (ancienne version)** : son flux H.264 contient des
  zéros que la norme interdit ; RustNVR coupait la session toutes les
  quelques secondes (« invalid sequence 00 00 00 21 »), d'où des segments de
  4 à 8 s et des trous. Ces zéros sont maintenant gardés tels quels, comme le
  fait FFmpeg (copie corrigée de Retina dans `crates/retina`, voir
  `PATCH.md`). Merci stefsec pour l'analyse !
- **Son à travers go2rtc** : go2rtc donne un nouvel identifiant de session à
  chaque piste ; RustNVR refusait la piste audio (« session id changed »). Il
  garde maintenant le premier, comme FFmpeg.

## 2026.11.08 (2026-11-13)

### Nouveautés
- **Interface dans Home Assistant** (ingress) : RustNVR s'affiche dans la
  barre latérale de Home Assistant grâce à la nouvelle app « RustNVR Proxy »
  (dossier `homeassistant/` ; ce dépôt s'ajoute tel quel au magasin d'apps).
  RustNVR lit le préfixe `X-Ingress-Path` et l'applique à ses fichiers, à
  son API et à ses liens, et accepte d'être affiché dans une page de Home
  Assistant (même origine seulement). Voir
  [le wiki](https://github.com/Guiyomee/RustNVR/wiki/FR-Home-Assistant).
  Merci cddu33 (#11) !
- **IA plus exigeante quand la caméra est en vision nocturne** (Paramètres →
  IA → « Plus exigeante la nuit ») : au lieu d'heures fixes, le seuil de nuit
  suit chaque caméra dès qu'elle passe en noir et blanc, y compris un jour
  sombre ou dans un garage.
- **Flèches PTZ dans Home Assistant** : boutons « PTZ gauche / droite / haut
  / bas / zoom avant / zoom arrière » pour chaque caméra motorisée, à mettre
  sur un tableau de bord ou dans une automatisation (« tourne vers le portail
  quand on sonne »), en plus du choix des positions enregistrées.
- **Ordre des caméras commun à tous les appareils** : l'ordre choisi en
  glissant les vignettes de la vue d'ensemble est gardé par RustNVR, et non
  plus par chaque navigateur ; ordinateur, téléphone et tous les comptes le
  retrouvent, sur toutes les pages. Seuls les administrateurs le changent ;
  l'ordre déjà choisi dans votre navigateur est repris. Le nombre de
  caméras par ligne reste propre à chaque appareil.
- **Vidéo dans les notifications** (Paramètres → Webhooks, Discord, ntfy et
  Telegram : « Envoyer aussi une courte vidéo ») : quelques secondes de
  l'événement (de 2 s avant à 15 s au plus), en second message environ une
  minute après, le temps que l'enregistrement soit fini ; légère (H.264,
  480 lignes) et masques de confidentialité compris.
- **Recherche dans les événements** : jusqu'à 30 jours d'un coup, par
  objet reconnu et par zone (choisissez une caméra pour filtrer ses zones),
  la recherche étant faite par RustNVR. Sur la timeline, les événements avec
  un objet reconnu sont marqués en vert et nommés (« Personne »), et leur
  vignette s'affiche au survol.
- **Programmation horaire** : la détection d'une caméra (onglet Détection →
  « Programmation ») et les notifications d'un webhook ne fonctionnent que
  les jours et aux heures choisis (par exemple la nuit, ou le week-end). En
  dehors, pas d'événement ni de notification, et une caméra « sur
  mouvement » n'enregistre pas, et la détection s'arrête (aucun calcul) ;
  l'enregistrement continu et les pannes ne changent pas.
- **Signets sur la timeline** (Lecture → « Signet ») : notez un moment
  (« livraison colis ») ; il apparaît sur la timeline et dans la liste
  « Signets du jour », d'où « Lire » y revient, sur tous les appareils.

### Corrections
- **Coupure du NAS** : le segment en cours quand le NAS tombe n'est plus
  perdu. Ses dernières secondes continuent sur le disque local, et ce qui
  était déjà sur le NAS est récupéré quelques minutes après son retour, sans
  attendre le prochain redémarrage de RustNVR.
- **Arrêt brutal** (coupure de courant, plantage) : un événement en cours se
  termine au dernier moment où RustNVR tournait (à 15 s près), et non plus à
  son début (durée nulle).
- La lecture d'une période (playlist HLS) désigne ses fichiers par des
  adresses relatives : elle fonctionne aussi derrière un préfixe.
- Derrière un proxy en HTTP (Home Assistant sur `http://…:8123` avec
  « RustNVR Proxy »), un RustNVR en HTTPS marquait son cookie de session
  `Secure` : le navigateur le refusait et l'interface restait sur la page de
  connexion. Le cookie suit maintenant le protocole du navigateur
  (`X-Forwarded-Proto`).
- L'image Docker de la 2026.11.07 n'avait pas été publiée sur GitHub : le
  contrôle du code échouait avec Rust 1.100, sorti entre-temps.

## 2026.11.07 (2026-11-12)

### Nouveautés
- **Fiche de la caméra** (onglet « Informations techniques ») : fabricant,
  modèle, firmware et numéro de série, lus par ONVIF ; Home Assistant les
  affiche aussi sur l'appareil de la caméra.
- **Redémarrer une caméra** par ONVIF, depuis sa page ou un bouton dans Home
  Assistant (port ONVIF réglé, compte administrateur de la caméra).
- **Vision nocturne** : RustNVR voit sur l'image quand une caméra passe en
  infrarouge (noir et blanc), quelle que soit sa marque ; étiquette dans
  l'interface et capteur « Vision nocturne » dans Home Assistant.
- **Mettre une caméra en pause** (page de la caméra, liste des caméras, et
  interrupteur « Caméra active » dans Home Assistant) : plus de connexion,
  d'enregistrement ni de détection jusqu'à la reprise ou au prochain
  redémarrage de RustNVR. Demandé sur le forum HACF.
- **Droits par caméra** (Paramètres → Utilisateurs) : un compte lecteur peut
  être limité à certaines caméras. Les autres n'existent pas pour lui : ni
  direct, ni enregistrements, ni événements, ni images, ni exports. Appliqué
  tout de suite, sans reconnexion.
- **Notifications ntfy et Telegram** (Paramètres → Webhooks) : chaque webhook
  a maintenant un type, choisi en tête du formulaire — webhook JSON, Discord,
  **ntfy** (une notification sur le téléphone, depuis ntfy.sh ou votre propre
  serveur) ou **Telegram** (un message d'un bot). Titre lisible (« Personne ·
  Jardin »), détail et image jointe, pour tous les types d'appel. Les
  webhooks Discord existants sont reconnus tels quels.
- **Notifications personnalisées** (Paramètres → Webhooks → « Personnaliser
  les messages ») : titre et texte au choix pour chaque type d'appel, avec
  des variables (`{objet} devant {camera} à {heure}`), priorité ntfy et
  envoi sans son sur Telegram. Et pour tous les webhooks : **au plus une
  notification toutes les X minutes par caméra**, pour ne pas en recevoir dix
  quand quelqu'un traîne devant la caméra (les pannes passent toujours).
- **Webhook « Erreur d'enregistrement »** : un appel quand l'enregistrement
  d'une caméra échoue (disque plein, erreur d'écriture…), un seul même si
  RustNVR réessaie, puis un autre quand il reprend. Message Discord aussi.
- **Activité des comptes** (Paramètres, administrateurs) : qui s'est connecté,
  depuis quelle adresse, les connexions refusées, et qui a modifié quoi
  (réglages, caméras, comptes, exports). Gardé 180 jours.

### Documentation
- Le guide d'installation et d'utilisation est maintenant le
  **[wiki](https://github.com/Guiyomee/RustNVR/wiki)**, en français et en anglais : Docker, Proxmox,
  Debian / Ubuntu, caméras, stockage, détection et IA, notifications, Home
  Assistant, comptes et sécurité, dépannage. `docs/DOCKER.md`,
  `docs/INSTALLATION.md` et `docs/HOME_ASSISTANT.md` y renvoient.

### Corrections
- La création d'un compte affichait « Réponse du serveur illisible » alors
  que le compte était bien créé.

### Sécurité
- Un compte lecteur n'a plus les pages Caméras et Stockage, et ses
  Paramètres se limitent à l'apparence et à son mot de passe ; le serveur ne
  lui donne plus les réglages (général, MQTT, points de stockage).

## 2026.11.06 (2026-11-11)

### Nouveautés
- **Republication RTSP** (Paramètres → Réseau, désactivée par défaut) : Home
  Assistant, Frigate ou VLC lisent les caméras depuis RustNVR
  (`rtsp://machine:8554/<caméra>`, `/<caméra>/sub` pour le sous-flux) : une
  seule connexion à la caméra. Flux renvoyés tels quels (H.264 / H.265, son
  AAC ou Opus), sans conversion ; RTSP sur TCP. Identifiant et mot de passe
  facultatifs, généraux ou propres à une caméra ; écoute sur `127.0.0.1` par
  défaut. Merci cddu33 (#5) !

### Sécurité
- **Derrière un reverse proxy** : `web.trusted_proxies` déclare le proxy ;
  les échecs de connexion bloquent alors le client réel, et non plus tout le
  monde derrière le proxy.
- `settings.ui.toml` est désormais écrit lisible par son seul propriétaire.
- **Dépendances** : audit automatique (`cargo audit`, `npm audit`) à chaque
  changement et chaque semaine, mises à jour proposées par Dependabot,
  actions GitHub épinglées par empreinte.

### Corrections
- La recherche de caméras ne liste plus la republication RTSP de RustNVR
  comme une caméra.
- **PTZ** : une caméra non motorisée qui a un port ONVIF (sonnette, caméra
  fixe) n'affiche plus de panneau « Pilotage PTZ » en erreur.
- Un sous-flux ajouté (ou remis) à une caméra existante sans retaper le mot
  de passe utilise maintenant celui qui est enregistré, comme le formulaire
  l'annonce (« inchangé ») ; il partait sans mot de passe et la caméra le
  refusait indéfiniment.

### Autres
- Dépendances à jour (jiff, toml, md-5, lucide-react, tailwindcss), proposées
  par Dependabot ; quatre bibliothèques devenues inutiles disparaissent.

## 2026.11.05 (2026-11-09)

### Nouveautés
- **Home Assistant** : sélecteur « Mode d'enregistrement » (continu, sur
  mouvement, arrêté), boutons « Créer un événement » (événement manuel de
  30 s, enregistré même en mode sur mouvement) et « Prendre une capture »
  (image tout de suite, entité « Capture »), interrupteur « Détection (toutes
  les caméras) » pour un mode présent / absent. La pause est affichée dans
  l'interface, avec un bouton pour reprendre.
- **Son dans le direct WebRTC** (« Faible latence ») pour les caméras G.711 ;
  bouton son, coupé au départ.
- **Démo en ligne** sur GitHub Pages (https://guiyomee.github.io/RustNVR/) ;
  l'interface servie par RustNVR n'a plus de mode démo (`?demo=1`).
- **Mises à jour** : le dépôt officiel est vérifié sans rien saisir ; un
  interrupteur dans À propos coupe la vérification. Un autre dépôt se règle
  dans `config.toml`.
- **README** en anglais et en français ; liste détaillée des fonctions dans
  `docs/FONCTIONNALITES.md`, compilation et tests dans `docs/DEVELOPPEMENT.md`.

### Corrections
- **Son G.711** : le direct et la relecture avec le son ne marchaient pas dans
  Chromium (Edge, Chrome).
- **Derrière Nginx Proxy Manager** : le direct est expliqué quand les WebSockets
  ne passent pas (case « Websockets Support ») ; documenté.
- **Port sous 1024** (`--port 80`) : le service peut écouter dessus, et
  `install.sh` vérifie que l'interface répond.
- **Mémoire de l'IA intégrée** : les analyses passent une à une ; YOLOX-l
  617 → 474 Mio.
- **`rustnvr` introuvable** dans `pct enter` / `pct exec` (Proxmox), dont le
  PATH n'a pas `/usr/local/bin` : `install.sh` ajoute des liens dans
  `/usr/bin` (installation neuve ; pour une mise à jour depuis la 2026.11.04,
  à la mise à jour suivante, car c'est le script déjà installé qui la fait).
- **Journal** : une erreur de connexion à une caméra tient sur une ligne (le
  client RTSP ajoutait deux lignes « conn: » et « msg: » sans date ni caméra).
- **PTZ** : une caméra motorisée qui ne gère pas les positions enregistrées
  (Imou Cruiser SE+) n'affichait pas ses flèches ; elle se pilote maintenant,
  sans positions (merci edouardkleinhans, #4).

### Sécurité (audit du 2026-11-08)
- Authentification Basic soumise au même blocage que la page de connexion ;
  calculs de mot de passe limités à quatre à la fois.
- WebSocket refusé depuis une page d'une autre origine.
- Blocage : 5 essais faux par adresse, 20 par compte (un inconnu ne peut plus
  bloquer l'administrateur avec 5 essais).
- En-tête Content-Security-Policy ; un compte lecteur ne voit plus la liste des
  comptes ni les identifiants MQTT, S3, SFTP.
- Certificat auto-signé valable 10 ans ; mots de passe du script LXC par
  variables d'environnement.

### Autres
- Script de release `scripts/release.sh` (export LF, compilation Debian 12,
  tests d'installation et de mise à jour) ; nettoyage du code (dépendances et
  fonctions inutilisées).

## 2026.11.04 (2026-11-08)

- **Son G.711** (PCMU, PCMA) des caméras converti en Opus et enregistré avec la
  vidéo.
- **Script LXC Proxmox** : menu complet (tous les réglages des Proxmox VE
  Helper-Scripts, retour arrière, résumé), réglages enregistrés, partage SMB
  monté sur l'hôte pour les enregistrements (#1).
- **IA plus exigeante la nuit** (seuil et plage horaire).
- **Aperçu d'une webcam USB** dans le formulaire ; commande
  `rustnvr reset-password`.
- Corrections : paquets vidéo mal formés ignorés (Reolink E1), formulaire de
  caméra qui se fermait par erreur, service systemd qui ne pouvait pas écrire
  sur un partage monté, version affichée `2026.11.04`, causes réelles des
  échecs de conversion FFmpeg.

## 2026.11.03 (2026-11-07)

- **Installation sans Docker** : archive précompilée à chaque release,
  `install.sh` et `rustnvr-update` (Debian, Ubuntu).
- **Conteneur LXC Proxmox VE** en une commande (#1).
- **Caméras motorisées** : pilotage PTZ en ONVIF, positions enregistrées (#3).
- **Webcams USB** sans go2rtc ni MediaMTX.
- **Aperçu en direct** au test de connexion d'une caméra.
- Docker : `RUSTNVR_WEB_LISTEN` ; sauvegardes restaurables d'une installation à
  une autre.
- Correction : conversions sur la carte graphique avec les pilotes VAAPI qui
  n'acceptent que la qualité constante (#2).

## 2026.11.02 (2026-11-06)

- **Image Docker publiée** (`ghcr.io/guiyomee/rustnvr`).
- **Passages de ligne** vérifiés par l'IA et comptage des présences.
- **Nouvelles alertes** : passage de ligne, caméra hors ligne / rétablie,
  stockage dégradé (cloche, webhooks, Discord, MQTT).
- **Page Images** et rejeu de l'IA ; les sept modèles YOLOX téléchargeables.
- **Sauvegarde et restauration** de la configuration, chiffrée.
- Changement : avec des zones, un objet reconnu hors de toutes les zones ne
  compte plus.

## 2026.11.01 (2026-11-04)

Première version publiée : enregistrement continu ou sur mouvement des flux
H.264 / H.265 sans réencodage, interface web (direct, relecture, événements,
stockage), détection de mouvement avec zones, reconnaissance d'objets
optionnelle, MQTT et Home Assistant, stockage local, NAS, S3 et SFTP, comptes
administrateur / lecteur, HTTPS intégré.
