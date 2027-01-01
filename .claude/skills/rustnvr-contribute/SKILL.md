---
name: rustnvr-contribute
description: How to contribute to RustNVR (in English and French, « contribuer à RustNVR »), from the idea to the pull request. Covers agreeing on the design, choosing the base branch, splitting the work, the rules that reviews check most, translations, testing, and writing the pull request. Use before starting a feature or a fix for RustNVR, before opening or updating a pull request, when a review asks for changes, and to tell the other developers about a work in progress on Discord (#chantiers).
---

# Contributing to RustNVR

*[Français](SKILL.fr.md)*

The method shared by everyone who works on RustNVR, people and AI assistants
alike. The rules of the code are in `AGENTS.md`, how pull requests are handled
in `CONTRIBUTING.md`: read both first. If this file disagrees with them, they
win.

For an assistant: talk to the contributor in their own language. With a French
speaker, read and quote `SKILL.fr.md`, next to this file: the same method in
French.

## 1. Agree before coding

For anything bigger than a small fix:

- look at the [roadmap](https://github.com/users/Guiyomee/projects/1), the
  open issues and the open pull requests: someone may already be on it;
- announce it in `#chantiers` on Discord (below), or in an issue: the need,
  what the user will see, what changes in the database, the API and the
  configuration;
- ask **which version it is for**: a beta mostly gets fixes, a large feature may
  have to wait for the next one;
- say **what you will touch**: the pages, the files everyone edits (menu,
  languages, API) and the migration number you take, so that nobody else takes
  the same;
- **respect the choices already made** (issues, pull requests, changelog). To
  change one, say so and wait for the answer, before coding;
- wait for an answer on the choices that are hard to undo: a new dependency, a
  stored format, a page that moves, anything that runs as root.

A security problem is never discussed in public, and never fixed in a public
pull request first: follow `SECURITY.md`.

### Tell the others: #chantiers

`#chantiers` is a forum of the RustNVR Discord for its contributors: **one
thread per piece of work**, so that nobody does the same thing twice. Without
access to it, an issue does the same job.

Announce yourself there when the work starts, then write when something
important changes, when the pull request is open, and when it stops. Not at
every commit. Write it by hand in Discord, in French or English.

A post is short and says what it means for a user, without code words:

```
**🖥️ Desktop mode**
What it is, in one or two sentences.
✅ Done: …
🚧 In progress: …
🧪 Tested: … / not tested: …
🔗 Pull request or branch
```

If you would rather have your assistant post for you, ask an admin of the
Discord for a **webhook**. Each contributor has their own, given in private:

- the address of a webhook **is a password**: whoever has it can write in the
  channel. Keep it in `~/.config/rustnvr/chantiers-webhook` (mode 0600), never
  in the repository, a log, a message or a screenshot. If it leaks, say so: an
  admin deletes it and gives another;
- show the text to the contributor, and send it once they agree;
- at most 2000 characters, and no mention (`allowed_mentions` stays empty);
- nothing private: no camera address, password, real picture, nor a security
  problem that is not fixed in a release.

```sh
HOOK=$(tr -d '\r\n ' < ~/.config/rustnvr/chantiers-webhook)
# New piece of work: a new thread. The answer gives "channel_id" (the thread)
# and "id" (the message): keep both.
# new.json: {"thread_name": "Desktop mode", "content": "…", "username": "<your name>",
#            "applied_tags": ["1588197626866696347"], "allowed_mentions": {"parse": []}}
curl -sS -H 'Content-Type: application/json' --data-binary @new.json "$HOOK?wait=true"
# News in the same thread (the same file without thread_name nor applied_tags):
curl -sS -H 'Content-Type: application/json' --data-binary @news.json "$HOOK?wait=true&thread_id=<thread>"
# Correct a message already sent:
curl -sS -X PATCH -H 'Content-Type: application/json' --data-binary @news.json "$HOOK/messages/<message>?thread_id=<thread>"
```

Write the JSON in a UTF-8 file, never on the command line (accents and emojis
break there). Tags: free `1588197626866696346`, in progress
`1588197626866696347`, in review `1588197626866696348`, done
`1588197626866696349`. A webhook sets them only when it creates the thread: ask
an admin to change them afterwards.

## 2. Start from the right branch

**First check whether a beta is in progress**, and line up with it:

```sh
gh release list -R Guiyomee/RustNVR -L 3    # or the Releases page
```

- The newest one is a « Pre-release »: a beta is in progress. Start from
  `beta`, and open the pull request against `beta`. Read its notes: what you
  plan may already be in it.
- The newest one is « Latest »: no beta. Start from `main`, and open the pull
  request against `main`.

Check again just before opening the pull request: a beta may have started or
ended meanwhile.

Everyone works in their own **fork**: `origin` is your fork, `upstream`
is RustNVR. Once:

```sh
git clone https://github.com/<you>/RustNVR.git && cd RustNVR
git remote add upstream https://github.com/Guiyomee/RustNVR.git
```

Then, for each pull request, a new branch from `upstream/beta` (or
`upstream/main` without a beta), **never from your fork's own `main`**, which may
be late or hold other changes:

```sh
git fetch upstream
git switch --no-track -c my-change upstream/beta          # or upstream/main
# … work, commit, then:
git push -u origin my-change
gh pr create --repo Guiyomee/RustNVR --base beta          # or --base main
```

When `beta` has moved: `git fetch upstream && git rebase upstream/beta`, test
again, then `git push --force-with-lease` (on your own branch only).

If you also publish **your own version** from your fork, keep it on a branch of
its own: its version numbers, its changelog sections and its other features do
not belong in a pull request. Bring over only the commits of the subject, with
`git cherry-pick`, on a branch started as above.

Commit with an e-mail linked to your GitHub account (the
`<id>+<login>@users.noreply.github.com` one keeps yours private): without it
GitHub cannot count you as a contributor.

## 3. Cut the work in pieces

- One subject per pull request. A reviewer must be able to read it in one go.
- A large feature comes as a series, each part useful and safe alone. Example
  for backups: the engine **with restoring** first, then the notifications,
  then each extra destination.
- Open the next part once the previous one is in `beta`, then rebase.
- No reformatting or renaming of code the change does not need.
- **Easy to take out.** Separate commits, each one building, no clean-up mixed
  with the feature: if a beta shows a problem, the feature can be removed without
  breaking the rest. Something experimental is off by default.
- **Few conflicts.** Add your texts without sorting the language files again, and
  do not update the other libraries along the way (no plain `cargo update` or
  `npm update`).

## 4. What reviews check most

- **Recording comes first.** It never waits for, nor fails because of, what
  you add, and the video is never decoded to be recorded.
- **Cost.** RustNVR runs on a Raspberry Pi: nothing should run while nobody
  looks. Measure the CPU and the memory of anything that runs all the time.
- **Deleting.** Code that deletes files or rows must be safe when a disk is
  missing, a list is empty or the program stops halfway.
- **Secrets.** Never in a log line, an error, an API answer, a test or a
  commit. A stored secret is not reused when the address it is sent to changes,
  and outgoing requests do not follow redirects.
- **Rights.** Each new route decides who may call it: administrator, viewer,
  viewer limited to some cameras, API token, read-only token. Write a test for
  the refusals.
- **Untrusted input.** Cameras, servers and uploaded files may lie: bound
  sizes, counts and depth. File names from a request never leave their folder.
- **Personal data.** Faces, plates and accounts are encrypted before they
  leave the machine.
- **Root.** Nothing new runs as root without an agreement first.
- **Updates.** An existing installation starts unchanged after an update:
  new settings have a default, old addresses of pages keep working.
- **Database.** A new migration takes the next free number of the base branch.
  A migration already published, even in a beta, is never edited.
- **Interface.** It works on a phone, in a window of the desktop mode, and
  under Home Assistant (relative addresses).

## 5. Languages

**Talking.** Issues, pull requests and Discord posts: French or English, as you
prefer. Code, comments, log messages and commit messages: English. The
documents of the project: French; write them in English if you do not speak
French, they will be translated.

**The interface holds no words.** Every text is a key (details in
`web/src/locales/README.md`):

- `t('area.name')`, with values in a second argument:
  `t('events.selectedCount', { count })`. Never glue pieces of sentences
  together: the order of the words changes with the language;
- each new key goes into `en.json` (the reference) **and** `fr.json` (must be
  complete), else `npm run build` fails. No French? Write your best text and
  say so in the pull request;
- other languages (`da.json`…) may lack a key: English shows instead. Do not
  fill them with an automatic translation, their translators will;
- changing the meaning of a text means a new key, so that old translations do
  not lie; fixing a typo does not;
- leave room: German or Danish words can be much longer than English ones;
- look at the page in both languages before the pull request.

Texts sent by the server (webhooks, names of the Home Assistant entities) come
from the same files: no sentence written in the Rust code.

## 6. Test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd web && npm ci && npm run build      # when web/ changed
```

- A fix comes with a test that fails without it, when that is possible.
- An interface change is tried in a real browser, wide and narrow.
- What touches a camera is tried on one, or said to be untested.

## 7. Documents, in the same pull request

- `CHANGELOG.md`, under « Non publiée »: one line for what a user will notice,
  written for them. French if you can; English is fine, it will be translated.
- `API_CONTRACT.md`, `web/src/types/api.ts` and `dto.rs` together.
- Leave alone the version numbers and the documents of your own design work.

## 8. Open the pull request

Fill in the form that GitHub shows (`.github/PULL_REQUEST_TEMPLATE.md`; `gh pr
create` needs its text in the body). It says, in this order:

1. what it changes for the user, and why;
2. the choices that deserve an opinion;
3. what changes in the database, the API, the configuration, the dependencies,
   and **whether one can go back to the previous version**: a migration or a new
   setting often keeps the older one from starting, and testers must be told;
4. **what was tested, and how**;
5. **what was not tested**: an honest gap is welcome, a hidden one costs a
   beta to everyone.

Add a screenshot for an interface change, without real camera pictures,
addresses or plates.

The maintainer does not merge it on GitHub: the commits are taken into the
development repository under your name, adapted if needed, and come back with
the next beta or release. The pull request is then closed with a note. So:

- keep commits clean and meaningful, they are kept;
- answer a review with new commits, without rewriting those already read;
- when `beta` moves, rebase and say so;
- **once the maintainer says that it is taken, the pull request is frozen**: add
  nothing to it, it would be missed. A fix goes in a new pull request, from the
  `beta` that holds your code.

## 9. With an AI assistant

Welcome, with the contributor in charge:

- they read and understand every line before the pull request, and can answer
  for it;
- the assistant shows the pull request, a comment or an issue before sending
  it, and sends it only once they agree;
- it never invents a test result: a command that was not run is "not tested";
- no link to a private session in commits, and no real `config.toml`, log or
  recording pasted anywhere.

## Before you click

- [ ] checked whether a beta is in progress: right branch, up to date with it
- [ ] one subject, easy to take out, no version number changed
- [ ] fmt, clippy, tests and web build pass
- [ ] rights of the new routes tested, nothing secret in the diff
- [ ] changelog and API contract done, texts in English and French
- [ ] tested, not tested and going back to the previous version written down
- [ ] the thread in #chantiers says that the pull request is open
