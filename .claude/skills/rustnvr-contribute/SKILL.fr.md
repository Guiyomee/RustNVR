# Contribuer à RustNVR

*[English](SKILL.md)*

La méthode commune à tous ceux qui travaillent sur RustNVR, personnes et
assistants IA. Les règles du code sont dans `AGENTS.md`, le traitement des pull
requests (PR) dans `CONTRIBUTING.md` : lisez d'abord les deux. En cas de
désaccord avec cette page, ce sont eux qui comptent.

## 1. Se mettre d'accord avant de coder

Pour tout ce qui dépasse une petite correction :

- regardez la [feuille de route](https://github.com/users/Guiyomee/projects/1),
  les issues et les PR ouvertes : quelqu'un est peut-être déjà dessus ;
- annoncez-vous dans `#chantiers` sur Discord (ci-dessous), ou dans une issue :
  le besoin, ce que l'utilisateur verra, ce qui change dans la base de données,
  l'API et la configuration ;
- demandez **pour quelle version c'est** : une bêta reçoit surtout des
  corrections, une grosse nouveauté doit parfois attendre la suivante ;
- dites **ce que vous allez toucher** : les pages, les fichiers que tout le monde
  modifie (menu, langues, API) et le numéro de migration que vous prenez, pour
  que personne d'autre ne prenne le même ;
- **respectez les choix déjà faits** (issues, PR, journal des versions). Pour en
  changer un, dites-le et attendez la réponse, avant de coder ;
- attendez une réponse sur les choix difficiles à défaire : une nouvelle
  dépendance, un format enregistré, une page qui change de place, tout ce qui
  tourne en root.

Un problème de sécurité ne se discute jamais en public, et ne se corrige jamais
d'abord dans une PR publique : suivez `SECURITY.md`.

### Prévenir les autres : #chantiers

`#chantiers` est un forum du Discord de RustNVR, pour ses contributeurs : **un
fil par travail en cours**, pour que personne ne fasse la même chose deux fois.
Sans accès à ce salon, une issue fait l'affaire.

Annoncez-vous au début du travail, puis écrivez quand quelque chose d'important
change, quand la PR est ouverte, et quand vous arrêtez. Pas à chaque commit.
Écrivez-le vous-même dans Discord, en français ou en anglais.

Un message est court et dit ce que cela change pour un utilisateur, sans mots de
code :

```
**🖥️ Mode « Bureau »**
Ce que c'est, en une ou deux phrases.
✅ Fait : …
🚧 En cours : …
🧪 Testé : … / pas testé : …
🔗 PR ou branche
```

Si vous préférez que votre assistant publie pour vous, demandez un **webhook** à
un admin du Discord. Chacun a le sien, donné en privé :

- l'adresse d'un webhook **est un mot de passe** : qui l'a peut écrire dans le
  salon. Gardez-la dans `~/.config/rustnvr/chantiers-webhook` (mode 0600),
  jamais dans le dépôt, un journal, un message ou une capture. Si elle fuit,
  dites-le : un admin la supprime et en donne une autre ;
- l'assistant montre le texte, et l'envoie une fois que vous êtes d'accord ;
- 2000 caractères au plus, et aucune mention (`allowed_mentions` reste vide) ;
- rien de privé : ni adresse de caméra, ni mot de passe, ni vraie image, ni
  problème de sécurité pas encore corrigé dans une version publiée.

```sh
HOOK=$(tr -d '\r\n ' < ~/.config/rustnvr/chantiers-webhook)
# Nouveau travail : un nouveau fil. La réponse donne "channel_id" (le fil) et
# "id" (le message) : gardez les deux.
# new.json : {"thread_name": "Mode Bureau", "content": "…", "username": "<votre nom>",
#             "applied_tags": ["1588197626866696347"], "allowed_mentions": {"parse": []}}
curl -sS -H 'Content-Type: application/json' --data-binary @new.json "$HOOK?wait=true"
# Des nouvelles dans le même fil (le même fichier sans thread_name ni applied_tags) :
curl -sS -H 'Content-Type: application/json' --data-binary @news.json "$HOOK?wait=true&thread_id=<fil>"
# Corriger un message déjà envoyé :
curl -sS -X PATCH -H 'Content-Type: application/json' --data-binary @news.json "$HOOK/messages/<message>?thread_id=<fil>"
```

Écrivez le JSON dans un fichier en UTF-8, jamais dans la ligne de commande (les
accents et les émojis s'y abîment). Étiquettes : libre `1588197626866696346`, en
cours `1588197626866696347`, en revue `1588197626866696348`, fait
`1588197626866696349`. Un webhook ne les pose qu'à la création du fil : demandez
ensuite à un admin de les changer.

## 2. Partir de la bonne branche

**Vérifiez d'abord si une bêta est en cours**, et calez-vous dessus :

```sh
gh release list -R Guiyomee/RustNVR -L 3    # ou la page Releases
```

- La plus récente est une « Pre-release » : une bêta est en cours. Partez de
  `beta`, et ouvrez la PR vers `beta`. Lisez ses notes : ce que vous prévoyez y
  est peut-être déjà.
- La plus récente est « Latest » : pas de bêta. Partez de `main`, et ouvrez la PR
  vers `main`.

Vérifiez encore juste avant d'ouvrir la PR : une bêta a pu commencer ou se
terminer entre-temps.

Chacun travaille dans son propre **fork** : `origin` est votre fork,
`upstream` est RustNVR. Une seule fois :

```sh
git clone https://github.com/<vous>/RustNVR.git && cd RustNVR
git remote add upstream https://github.com/Guiyomee/RustNVR.git
```

Puis, pour chaque PR, une nouvelle branche à partir d'`upstream/beta` (ou
d'`upstream/main` sans bêta), **jamais à partir du `main` de
votre fork**, qui peut être en retard ou contenir d'autres changements :

```sh
git fetch upstream
git switch --no-track -c mon-changement upstream/beta     # ou upstream/main
# … le travail, les commits, puis :
git push -u origin mon-changement
gh pr create --repo Guiyomee/RustNVR --base beta          # ou --base main
```

Quand `beta` a avancé : `git fetch upstream && git rebase upstream/beta`, tester
à nouveau, puis `git push --force-with-lease` (sur votre branche seulement).

Si vous publiez aussi **votre propre version** depuis votre fork, gardez-la sur
une branche à part : ses numéros de version, ses sections du journal et ses
autres fonctions n'ont pas leur place dans une PR. Reprenez seulement les commits
du sujet, avec `git cherry-pick`, sur une branche créée comme ci-dessus.

Faites vos commits avec une adresse e-mail reliée à votre compte GitHub (celle en
`<id>+<compte>@users.noreply.github.com` garde la vôtre privée) : sans cela,
GitHub ne peut pas vous compter comme contributeur.

## 3. Découper le travail

- Un seul sujet par PR. Un relecteur doit pouvoir la lire en une fois.
- Une grosse fonction arrive en plusieurs parties, chacune utile et sûre à elle
  seule. Exemple pour des sauvegardes : le moteur **avec la restauration**
  d'abord, puis les notifications, puis chaque destination en plus.
- Ouvrez la partie suivante une fois la précédente dans `beta`, puis faites un
  rebase.
- Pas de remise en forme ni de renommage dont le changement n'a pas besoin.
- **Facile à retirer.** Des commits séparés, qui compilent chacun, sans nettoyage
  mélangé à la nouveauté : si une bêta montre un problème, on retire la fonction
  sans casser le reste. Ce qui est expérimental est coupé par défaut.
- **Peu de conflits.** Ajoutez vos textes sans retrier les fichiers de langue, et
  ne mettez pas à jour les autres bibliothèques au passage (pas de `cargo update`
  ni de `npm update` seuls).

## 4. Ce que la relecture vérifie le plus

- **L'enregistrement passe avant tout.** Il n'attend jamais ce que vous ajoutez
  et n'échoue jamais à cause de votre ajout, et la vidéo n'est jamais décodée pour être
  enregistrée.
- **Le coût.** RustNVR tourne sur un Raspberry Pi : rien ne doit tourner quand
  personne ne regarde. Mesurez le processeur et la mémoire de tout ce qui tourne
  en permanence.
- **Les suppressions.** Un code qui supprime des fichiers ou des lignes doit
  rester sûr quand un disque manque, qu'une liste est vide ou que le programme
  s'arrête au milieu.
- **Les secrets.** Jamais dans un journal, une erreur, une réponse de l'API, un
  test ou un commit. Un secret enregistré n'est pas réutilisé quand l'adresse à
  laquelle il part change, et les requêtes sortantes ne suivent pas les
  redirections.
- **Les droits.** Chaque nouvelle route décide qui peut l'appeler :
  administrateur, lecteur, lecteur limité à certaines caméras, jeton d'API, jeton
  en lecture seule. Écrivez un test pour les refus.
- **Les données reçues.** Caméras, serveurs et fichiers envoyés peuvent mentir :
  limitez les tailles, les nombres et la profondeur. Un nom de fichier venu d'une
  requête ne sort jamais de son dossier.
- **Les données personnelles.** Visages, plaques et comptes sont chiffrés avant
  de quitter la machine.
- **Root.** Rien de nouveau ne tourne en root sans accord préalable.
- **Les mises à jour.** Une installation existante démarre sans changement après
  une mise à jour : les nouveaux réglages ont une valeur par défaut, les anciennes
  adresses des pages marchent toujours.
- **La base de données.** Une nouvelle migration prend le numéro libre suivant de
  la branche de départ. Une migration déjà publiée, même en bêta, ne se modifie
  jamais.
- **L'interface.** Elle marche sur un téléphone, dans une fenêtre du mode
  « Bureau » et dans Home Assistant (adresses relatives).

## 5. Les langues

**Pour se parler.** Issues, PR et messages Discord : français ou anglais, comme
vous préférez. Code, commentaires, journaux et messages de commit : anglais. Les
documents du projet : français ; écrivez-les en anglais si vous ne parlez pas
français, ils seront traduits.

**L'interface ne contient pas de mots.** Chaque texte est une clé (détails dans
`web/src/locales/README.md`) :

- `t('area.name')`, avec les valeurs en second argument :
  `t('events.selectedCount', { count })`. Ne collez jamais des morceaux de
  phrases : l'ordre des mots change d'une langue à l'autre ;
- chaque nouvelle clé va dans `en.json` (la référence) **et** dans `fr.json` (qui
  doit être complet), sinon `npm run build` échoue. Pas à l'aise dans l'une des
  deux ? Écrivez votre meilleur texte et dites-le dans la PR ;
- il peut manquer une clé aux autres langues (`da.json`…) : l'anglais s'affiche à
  la place. Ne les remplissez pas avec une traduction automatique, leurs
  traducteurs s'en chargent ;
- changer le sens d'un texte demande une nouvelle clé, pour que les anciennes
  traductions ne mentent pas ; corriger une faute, non ;
- laissez de la place : un mot allemand ou danois peut être bien plus long ;
- regardez la page dans les deux langues avant la PR.

Les textes envoyés par le serveur (webhooks, noms des entités Home Assistant)
viennent des mêmes fichiers : pas de phrase écrite dans le code Rust.

## 6. Tester

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd web && npm ci && npm run build      # si web/ a changé
```

- Une correction vient avec un test qui échoue sans elle, quand c'est possible.
- Un changement d'interface s'essaie dans un vrai navigateur, large et étroit.
- Ce qui touche une caméra s'essaie sur une caméra, ou est annoncé non testé.

## 7. Les documents, dans la même PR

- `CHANGELOG.md`, sous « Non publiée » : une ligne sur ce que l'utilisateur
  remarquera, écrite pour lui. En français si possible ; l'anglais convient, il
  sera traduit.
- `API_CONTRACT.md`, `web/src/types/api.ts` et `dto.rs` ensemble.
- Ne changez pas les numéros de version, et n'ajoutez pas vos documents de
  conception.

## 8. Ouvrir la PR

Remplissez le formulaire que GitHub affiche (`.github/PULL_REQUEST_TEMPLATE.md` ;
avec `gh pr create`, mettez son texte dans la description). Il dit, dans cet
ordre :

1. ce qu'elle change pour l'utilisateur, et pourquoi ;
2. les choix qui méritent un avis ;
3. ce qui change dans la base de données, l'API, la configuration, les
   dépendances, et **si on peut revenir à la version d'avant** : une migration ou
   un nouveau réglage empêche souvent l'ancienne de démarrer, et les testeurs
   doivent le savoir ;
4. **ce qui a été testé, et comment** ;
5. **ce qui n'a pas été testé** : un manque annoncé est bienvenu, un manque caché
   coûte une bêta à tout le monde.

Ajoutez une capture pour un changement d'interface, sans vraie image de caméra,
adresse ni plaque.

Le mainteneur ne la fusionne pas sur GitHub : les commits sont repris dans le
dépôt de développement à votre nom, adaptés au besoin, et reviennent avec la bêta
ou la version suivante. La PR est alors fermée avec un mot. Donc :

- gardez des commits propres et parlants, ils sont conservés ;
- répondez à une relecture par de nouveaux commits, sans réécrire ceux déjà lus ;
- quand `beta` avance, faites un rebase et dites-le ;
- **une fois que le mainteneur dit qu'elle est reprise, la PR est figée** :
  n'y ajoutez plus rien, ce serait oublié. Une correction va dans une nouvelle PR,
  à partir de la `beta` qui contient votre code.

## 9. Avec un assistant IA

Bienvenu, tant que le contributeur reste aux commandes :

- il lit et comprend chaque ligne avant la PR, et peut en répondre ;
- l'assistant montre la PR, le commentaire ou l'issue avant de l'envoyer, et ne
  l'envoie qu'avec son accord ;
- il n'invente jamais un résultat de test : une commande qui n'a pas été lancée
  est « non testée » ;
- pas de lien vers une session privée dans les commits, et ni vrai `config.toml`,
  ni journal, ni enregistrement collé où que ce soit.

## Avant de cliquer

- [ ] bêta en cours ou non vérifié : bonne branche, à jour avec elle
- [ ] un seul sujet, facile à retirer, aucun numéro de version changé
- [ ] fmt, clippy, tests et construction de l'interface passent
- [ ] droits des nouvelles routes testés, aucun secret dans la PR
- [ ] journal des versions et contrat d'API faits, textes en anglais et en français
- [ ] testé, non testé et retour à la version d'avant écrits
- [ ] le fil de #chantiers dit que la PR est ouverte
