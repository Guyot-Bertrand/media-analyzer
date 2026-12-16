# Paquet Ubuntu 22.04 (FFmpeg intégré) — plan d'exécution

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** publier un `.deb` Ubuntu 22.04 dont le binaire embarque un FFmpeg 8 réduit, lié en statique.

**Architecture:** un script construit FFmpeg (source officielle épinglée, composants réduits,
statique PIC, LGPL) dans un préfixe ; `cargo xtask package` lie ce FFmpeg quand
`FFMPEG_PKG_CONFIG_PATH` est posée ; l'essai Docker et la CI passent par les mêmes scripts.

**Tech Stack:** FFmpeg 8.0.x, rsmpeg 0.18 / rusty_ffmpeg 0.16.7 (liaison statique par pkg-config),
cargo-deb 3.8.0, Docker, GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-12-16-paquets-ubuntu-22.04-design.md`

## Global Constraints

- Le PDF `CMA-1820-User-Guide.pdf` n'est jamais commité ni empaqueté (dépôt public).
- Métadonnées publiées : noms et adresses factices, jamais ceux du porteur.
- Rien de fusionné, poussé ni tagué sans accord du porteur. Pas de sudo sur l'hôte.
- Machine partagée : pas de demande de fermer des applications, pas de relance pour cause de charge (une relance pour réseau ou miroir lent est permise) ; on n'arrête que ses propres processus et conteneurs.
- Rien d'écrit par un conteneur dans l'arbre du dépôt de l'hôte : copie par `git archive`, sortie par `docker cp`.
- Essais locaux avec `MA_UBUNTU_MIRROR=http://fr.archive.ubuntu.com/ubuntu` (archive.ubuntu.com très lent depuis cette machine).
- `contract/v1-names.txt` gelé ; corpus générés et publics seulement.
- Fichier livré : `media-analyzer_0.7.0_ubuntu22.04_amd64.deb` ; version Debian `0.7.0-1~ubuntu22.04` ; noms en `[A-Za-z0-9._-]`.
- FFmpeg : version 8.0.x fixée, archive officielle `https://ffmpeg.org/releases/ffmpeg-<v>.tar.xz`, SHA-256 vérifiée dans le script ; pas de `--enable-gpl` ni `--enable-nonfree`.
- Les paquets 24.04, 26.04 et Fedora 44 ne changent pas de comportement.
- Commits en français, style conventionnel, terminés par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Décodeur ou filtre manquant dans le FFmpeg réduit : le paquet s'installe mais une vidéo HEVC ou MPEG-2 ne s'ouvre pas — preuve de décodage des trois codecs avec ce FFmpeg (Tâche 1).
2. Liaison à moitié statique : le binaire livré tire encore une `libav*` du système ou une bibliothèque absente de 22.04 — `ldd` sans `libav`/`libsw`/`libpostproc`, sans `not found` (Tâche 2).
3. Variables `FFMPEG_*` qui fuient dans les constructions 24.04/26.04/Fedora : elles doivent rester liées au FFmpeg du système (Tâches 1 et 3).
4. Cache de FFmpeg en CI rendu périmé par une modification du script : clé de cache dérivée du contenu du script (Tâche 3).
5. Licence : l'avis LGPL de FFmpeg et l'adresse de sa source présents dans `/usr/share/doc/media-analyzer/copyright` du paquet 22.04 (Tâche 2).

---

### Task 1: FFmpeg 8 réduit et liaison statique dans xtask

**Files:**
- Create: `packaging/ci/build-ffmpeg.sh <préfixe>` — télécharge, vérifie, configure, construit et installe FFmpeg dans `<préfixe>` (`lib/*.a`, `lib/pkgconfig/*.pc`, `include/`) ; idempotent (ne refait rien si `<préfixe>` contient déjà la même version) ; dépendances de construction (nasm, libva-dev, libdrm-dev, pkg-config…) installées par `deb-build-deps.sh` (Tâche 2), le script échoue clairement s'il en manque une.
- Modify: `xtask/src/ci.rs` (`libavcodec_feature`) et `xtask/src/package.rs` (étape « build media-analyzer ») — quand `FFMPEG_PKG_CONFIG_PATH` est posée : `pkg-config` interrogé avec `PKG_CONFIG_PATH` = cette valeur, et `FFMPEG_LINK_MODE=static` transmis à la construction ; sinon comportement actuel inchangé.
- Modify: `BUILD.md` (construction avec FFmpeg intégré).

**Interfaces:**
- Produces: `packaging/ci/build-ffmpeg.sh <préfixe>` ; contrat d'environnement `FFMPEG_PKG_CONFIG_PATH=<préfixe>/lib/pkgconfig` ⇒ liaison statique, utilisé par les Tâches 2 et 3.

- [ ] **Step 1: tests xtask qui échouent** — `libavcodec_feature` (ou une fonction pure extraite, par exemple `pkg_config_env(ffmpeg_pc: Option<&str>) -> Vec<(String, String)>`) : avec `Some("/opt/ff/lib/pkgconfig")` renvoie `PKG_CONFIG_PATH` = ce chemin ; les étapes de `steps(...)` pour une construction avec FFmpeg intégré portent `FFMPEG_LINK_MODE=static` et `FFMPEG_PKG_CONFIG_PATH` dans l'environnement de « build media-analyzer » ; sans la variable, aucune des deux (Review Focus 3).
- [ ] **Step 2:** `cargo test -p xtask` — échecs attendus.
- [ ] **Step 3: implémenter** ; `cargo test -p xtask`, clippy, fmt verts.
- [ ] **Step 4: écrire `build-ffmpeg.sh`** — options : `--disable-everything --disable-programs --disable-doc --disable-network --disable-autodetect --enable-static --disable-shared --enable-pic --enable-vaapi --enable-libdrm` (selon ce que FFmpeg 8 exige pour VA-API), décodeurs `h264,hevc,mpeg2video`, parseurs correspondants, hwaccels `h264_vaapi,hevc_vaapi,mpeg2_vaapi`, filtres `buffer,buffersink,scale_vaapi` (et `format`/`null` si le graphe l'exige) ; ajuster d'après les erreurs réelles. `shellcheck` propre.
- [ ] **Step 5: preuve de décodage (Review Focus 1)** dans un conteneur `ubuntu:22.04` jetable (copie par `git archive`, miroir fr) : dépendances, `build-ffmpeg.sh /opt/ffmpeg`, puis tests du moteur qui décodent réellement H.264, HEVC et MPEG-2 avec `FFMPEG_PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig FFMPEG_LINK_MODE=static` (par exemple `cargo test -p ma-ffmpeg -p ma-decode --features ma-ffmpeg/ffmpeg8` sur le corpus généré dans le conteneur ; si le corpus exige un outil absent, le dire et choisir une autre preuve équivalente). Consigner commandes et résultats. Si `mold` 1.0 de jammy fait échouer l'édition des liens, repli sur l'éditeur par défaut pour ce cas seulement (par `--config` ou variable, sans toucher la configuration de l'hôte), documenté.
- [ ] **Step 6: commit** `build(package): FFmpeg 8 réduit lié en statique pour Ubuntu 22.04`.

### Task 2: paquet 22.04 de bout en bout (essai local)

**Files:**
- Modify: `packaging/ci/deb-build-deps.sh` — sur `VERSION_ID=22.04` : dépendances de construction de FFmpeg au lieu des paquets `libav*-dev`.
- Modify: `packaging/ci/docker-trial.sh` — 22.04 : construit FFmpeg (`build-ffmpeg.sh`) dans le conteneur, pose `FFMPEG_PKG_CONFIG_PATH`, puis `cargo xtask package --format deb` ; contrôles croisés étendus aux trois versions Ubuntu.
- Modify: `packaging/ci/verify-deb.sh` — si le binaire ne dépend d'aucune `libavcodec` : exiger qu'il ne dépende d'aucune `libav*`/`libsw*`/`libpostproc` et qu'il contienne la marque de FFmpeg intégré (chaîne de version `Lavc` ou équivalent robuste) ; sinon contrôles actuels.
- Modify: `packaging/copyright` (ou mécanisme équivalent) — paragraphe FFmpeg : LGPL-2.1-or-later, version, adresse de la source, `packaging/ci/build-ffmpeg.sh` ; tests xtask d'identité et de licences verts.

**Interfaces:**
- Consumes: Tâche 1 (`build-ffmpeg.sh`, contrat `FFMPEG_PKG_CONFIG_PATH`).

- [ ] **Step 1:** modifications ci-dessus, `shellcheck` propre, `cargo test -p xtask` vert.
- [ ] **Step 2:** `MA_UBUNTU_MIRROR=http://fr.archive.ubuntu.com/ubuntu packaging/ci/docker-trial.sh 22.04` vert : fichier `media-analyzer_0.7.0_ubuntu22.04_amd64.deb`, `verify-deb.sh` vert dans un `ubuntu:22.04` propre (Review Focus 2 : `ldd` sans `libav`, `libsw`, `libpostproc`, sans `not found` ; serveur qui répond 200).
- [ ] **Step 3: contrôles croisés** : `0.6.0-1 < 0.7.0-1~ubuntu22.04 < 0.7.0-1~ubuntu24.04 < 0.7.0-1~ubuntu26.04` ; constater ce que fait le paquet 22.04 installé sur 24.04 (s'installe-t-il ? fonctionne-t-il ?) et le consigner — pas d'exigence, seulement un constat pour INSTALL.md.
- [ ] **Step 4: Review Focus 5** : `dpkg-deb -x` du paquet, l'avis FFmpeg est dans `usr/share/doc/media-analyzer/copyright`.
- [ ] **Step 5:** rejouer `docker-trial.sh 26.04` (aucune régression des autres paquets) ; propreté : `git status`, aucun fichier root, aucun conteneur `ma-trial-*` restant.
- [ ] **Step 6: commit** `build(package): paquet Ubuntu 22.04 avec FFmpeg intégré, essai local`.

### Task 3: CI à quatre paquets et documentation

**Files:**
- Modify: `.github/workflows/ci.yml` — 22.04 dans la matrice `deb` / `verify-deb` ; pour 22.04, construction de FFmpeg avant `cargo xtask package`, avec `actions/cache` dont la clé dépend de `hashFiles('packaging/ci/build-ffmpeg.sh')` (Review Focus 4) ; `FFMPEG_PKG_CONFIG_PATH` posée seulement dans la cellule 22.04 (Review Focus 3) ; `release` exige quatre paquets (`…_ubuntu22.04_amd64.deb` en plus).
- Modify: `docs/INSTALL.md`, `BUILD.md`, `docs/versions/0.7.0.md`, `docs/05-feuille-de-route-mvp.md` (FFmpeg intégré à monter à chaque version, sans correctifs de sécurité d'Ubuntu ; vérifications seulement au tag).

- [ ] **Step 1:** workflow modifié ; `actionlint` (image Docker `rhysd/actionlint:latest`) et analyse YAML sans erreur.
- [ ] **Step 2:** docs à jour.
- [ ] **Step 3:** `cargo test -p xtask` vert ; `cargo xtask ci` complet vert.
- [ ] **Step 4: commit** `ci(package): paquet Ubuntu 22.04 avec FFmpeg intégré publié avec les autres`.

---

### Task 4 (ajoutée le 2026-12-16 par ruling du contrôleur, constat de la Tâche 1) : image sautée par le décodeur signalée corrompue

**Constat (Tâche 1)** : avec FFmpeg 8 (8.0.4 intégré au paquet 22.04, et FFmpeg 8 système d'Ubuntu
26.04), le test `corrupted_au_real_decoder` (`crates/ma-ffmpeg/tests/modes.rs:416`) échoue pour
`hevc_720p_main10` : une AU P dont l'en-tête de tranche est mis à zéro (`CorruptingSource`) est
sautée par libavcodec sans erreur ni drapeau ; aucun `DecodeEvent::CorruptAu` n'est émis. Avec
FFmpeg 6 (hôte), l'erreur remonte et le test passe. La CI locale (`cargo xtask ci`) ne tourne que
sur FFmpeg 6 : jamais vu.

**Attendu** : quelle que soit la version de FFmpeg (6, 7, 8), une AU qui ne produit aucune image
alors que le décodeur a sorti des images au-delà d'elle (dans l'ordre de présentation, en tenant
compte du réordonnancement des B) est traitée comme corrompue : `DecodeEvent::CorruptAu` pour
son `decode_idx`, même chemin que `Navigator::record_corrupt` (`crates/ma-decode/src/navigator.rs:786`),
et la demande de cette image rend une erreur `FrameError::Decoder` ou `NotDecodable` comme
aujourd'hui pour une AU en erreur (pas de panique, pas d'attente infinie, pas de faux positif sur un
flux sain).

**Fichiers probables** : `crates/ma-decode/src/navigator.rs` (détection de la sortie manquante, cas
`Outcome::Missing { corrupt: None }` vers la ligne 729) ; éventuellement `crates/ma-decode/src/decoder.rs`
(type d'erreur ou de cause « image sautée par le décodeur ») ; tests.

**Tests** :
1. Test unitaire déterministe dans `ma-decode` (décodeur factice, voir `fake.rs` et
   `hardware_failure_is_injected_after_receives`) : un décodeur qui « avale » une AU sans erreur ni
   image ⇒ `CorruptAu` pour elle, image demandée refusée, images suivantes du GOP suivant correctes ;
   et un flux sain sans aucun `CorruptAu` (pas de faux positif, y compris avec B réordonnées et à la
   fin de flux / flush).
2. Sur FFmpeg 6 (hôte) : `cargo xtask ci` complet vert.
3. Sur FFmpeg 8 : `cargo test -p ma-ffmpeg --test modes` (et `--test oracle`, `-p ma-decode`) dans
   un conteneur `ubuntu:26.04` (FFmpeg 8 système, feature `ma-ffmpeg/ffmpeg8`) avec le corpus
   généré sur l'hôte puis copié (`git archive` + `docker cp`, comme la Tâche 1) ; `corrupted_au_real_decoder`
   vert. Échec connu sans rapport à laisser tel quel : `framemd5_oracle_checks_out_on_the_generated_corpus`
   si l'outil `ffmpeg` du conteneur ne connaît pas `-fps_mode` (le noter).
4. Pas de changement du contrat `contract/engine-api.ts` ni de `contract/v1-names.txt` (gelé) ;
   un nouveau code d'erreur interne éventuel ne doit pas sortir du contrat.

**Commit** : `fix(decode): AU sautée sans erreur par le décodeur signalée corrompue (FFmpeg 8)`.
Documenter dans docs/05 (constat, correctif, FFmpeg 8 non couvert par la CI locale : piste d'une
étape CI ou d'un essai Docker de tests moteur sur FFmpeg 8).
