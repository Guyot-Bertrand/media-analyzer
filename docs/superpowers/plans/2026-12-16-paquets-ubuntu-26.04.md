# Paquet Ubuntu 26.04 et retrait d'arm — plan d'exécution

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** publier la 0.7.0 avec trois paquets (Ubuntu 24.04, Ubuntu 26.04, Fedora 44), arm retiré.

**Architecture:** `cargo xtask package` donne au `.deb` une révision par version d'Ubuntu ; chaque
`.deb` est construit et vérifié dans un conteneur de sa version (scripts partagés entre la CI et
un essai local Docker) ; le workflow de tag publie les trois paquets.

**Tech Stack:** Rust (xtask), cargo-deb 3.8.0, cargo-generate-rpm, GitHub Actions, Docker (essai local).

**Spec:** `docs/superpowers/specs/2026-12-16-paquets-ubuntu-26.04-design.md`

## Global Constraints

> **Amendement (2026-12-16, ruling du contrôleur, tâche 3)** : les fichiers livrés s'appellent
> `media-analyzer_<v>_ubuntu<V>_amd64.deb` (`media-analyzer_0.7.0_ubuntu24.04_amd64.deb`,
> `media-analyzer_0.7.0_ubuntu26.04_amd64.deb`), car GitHub renomme les caractères spéciaux (dont
> `~`) des fichiers joints à une version. La version Debian reste `<v>-1~ubuntu<V>`. Les noms avec
> `~` cités plus bas (contraintes, tâches 2 et 3) sont ceux d'avant l'amendement.

- Le PDF `CMA-1820-User-Guide.pdf` n'est jamais commité ni empaqueté (dépôt public).
- Métadonnées publiées : noms et adresses factices (`Media Analyzer <media-analyzer@example.invalid>`), jamais ceux du porteur.
- Rien de fusionné, poussé ni tagué sans accord du porteur. Pas de sudo sur la machine hôte.
- Machine partagée : pas de demande de fermer des applications, pas de relance pour cause de charge ; on n'arrête que les processus et conteneurs qu'on a lancés.
- Rien d'écrit par un conteneur dans l'arbre du dépôt de l'hôte (fichiers root, `node_modules` ou `target/` d'une autre glibc) : le conteneur reçoit une copie (`git archive`), on en sort le paquet par `docker cp`.
- `contract/v1-names.txt` gelé ; tests sur corpus générés et publics seulement.
- Révision `.deb` : `1~ubuntu<VERSION_ID>` si `ID=ubuntu` et `VERSION_ID` non vide, sinon `1`. Noms attendus : `media-analyzer_0.7.0-1~ubuntu24.04_amd64.deb`, `media-analyzer_0.7.0-1~ubuntu26.04_amd64.deb`, `media-analyzer-0.7.0-1.fc44.x86_64.rpm`.
- Seule architecture : x86_64 (`amd64` / `x86_64`) ; toute autre est refusée avec un message.
- Commits en français, style conventionnel, terminés par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Mise à niveau d'Ubuntu 24.04 → 26.04 avec le paquet 24.04 installé : `dpkg --compare-versions` doit classer `0.6.0-1 < 0.7.0-1~ubuntu24.04 < 0.7.0-1~ubuntu26.04` (Tâche 2, essai).
2. Mauvais paquet pour la version : installer le `.deb` 24.04 sur 26.04 doit échouer à l'installation (dépendance `libavcodec60` introuvable), pas s'installer cassé (Tâche 2, essai).
3. Conteneur qui pollue le dépôt de l'hôte : après l'essai, `git status --porcelain` vide et aucun fichier root sous le dépôt (Tâche 2).
4. Publication qui ramasse le mauvais nombre de paquets : le job `release` exige exactement deux `.deb` (un par version) et un `.rpm` (Tâche 3).
5. Debian ou dérivée sans `ID=ubuntu` : révision `1` (Tâche 1, test).

---

### Task 1: révision `.deb` par version d'Ubuntu, x86_64 seul

**Files:**
- Modify: `xtask/src/package.rs` (`rpm_release` voisin, `steps`, `package_arch`, `package_file_name`, `run`, tests)
- Modify: `deny.toml:3-8`
- Modify: `BUILD.md` (§ paquets, vers la ligne 238)

**Interfaces:**
- Produces: `pub fn deb_revision(os_release: &str) -> String` ; `steps(...)` reçoit dans `release` la révision du format (`deb_revision` ou `rpm_release`) et passe `--deb-revision <release>` à `cargo deb` ; `package_file_name(Format::Deb, v, release, arch)` = `media-analyzer_{v}-{release}_{arch}.deb`.

- [ ] **Step 1: tests qui échouent**

```rust
#[test]
fn deb_revision_names_the_ubuntu_version() {
    assert_eq!(deb_revision("ID=ubuntu\nVERSION_ID=\"26.04\"\n"), "1~ubuntu26.04");
    assert_eq!(deb_revision("NAME=\"Ubuntu\"\nID=ubuntu\nVERSION_ID=\"24.04\"\n"), "1~ubuntu24.04");
    assert_eq!(deb_revision("ID=debian\nVERSION_ID=\"13\"\n"), "1");
    assert_eq!(deb_revision("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nVERSION_ID=\"22\"\n"), "1");
    assert_eq!(deb_revision("ID=ubuntu\nVERSION_ID=\"\"\n"), "1");
    assert_eq!(deb_revision(""), "1");
}
```

Étendre `steps_build_the_app_then_the_binary_then_the_package` : pour `Format::Deb` avec `release = "1~ubuntu26.04"`, les arguments de l'étape `cargo deb` contiennent `--deb-revision` suivi de `1~ubuntu26.04`. Étendre le test de `package_file_name` (ou en ajouter un) : `package_file_name(Format::Deb, "0.7.0", "1~ubuntu24.04", "amd64") == "media-analyzer_0.7.0-1~ubuntu24.04_amd64.deb"`. Remplacer `package_arch_follows_the_build_machine` : `x86_64` ⇒ `amd64` / `x86_64` ; `aarch64` ⇒ erreur dont le message contient `x86_64`, pour les deux formats.

- [ ] **Step 2:** `cargo test -p xtask package` — échecs attendus (fonction absente, argument absent, aarch64 accepté).
- [ ] **Step 3: implémenter** `deb_revision` (même lecture d'`os_release` que `rpm_release`, `ID` exactement `ubuntu`), le choix de la révision par format dans `run`, l'argument `--deb-revision`, le nom de fichier, et `package_arch` x86_64 seul (message : `architecture {arch} non prise en charge (x86_64 seulement)`). Mettre à jour les commentaires de doc.
- [ ] **Step 4:** `deny.toml` : `targets = ["x86_64-unknown-linux-gnu"]`, commentaire (« Plateforme livrée : Linux x86_64 (.deb Ubuntu 24.04 et 26.04, .rpm Fedora 44) »). Lancer `cargo deny check` ; une exemption de doublon devenue sans objet qui fait échouer ou avertir est retirée, avec son commentaire.
- [ ] **Step 5:** BUILD.md : noms de paquets (révision `1~ubuntu<VERSION_ID>`, `1` hors Ubuntu), x86_64 seul.
- [ ] **Step 6:** `cargo test -p xtask` (tout), `cargo clippy -p xtask --all-targets -- -D warnings`, `cargo deny check` — verts.
- [ ] **Step 7: commit** `feat(package): révision .deb par version d'Ubuntu, x86_64 seul`.

### Task 2: scripts partagés et essai local du paquet 26.04 dans Docker

**Files:**
- Create: `packaging/ci/deb-build-deps.sh` — installe les dépendances de construction Ubuntu (liste actuelle du job `deb` de `.github/workflows/ci.yml:75-80`, plus `git` et `ca-certificates`) ; `sudo` seulement si l'utilisateur n'est pas root ; variable `MA_LIBCLANG` facultative si un épinglage s'avère nécessaire (voir Step 4).
- Create: `packaging/ci/verify-deb.sh` — reprend mot pour mot les contrôles de l'étape « Vérifications du paquet installé » de `verify-deb` (`ci.yml`, à partir de la ligne 162), y compris l'absence des marqueurs de crochets de test ; prend le chemin du `.deb` en argument, l'installe (`apt-get install -y ./…`) puis vérifie.
- Create: `packaging/ci/docker-trial.sh <ubuntu-version>` — essai local : copie de `HEAD` par `git archive` dans un conteneur `ubuntu:<version>` nommé `ma-trial-<version>-<pid>`, `deb-build-deps.sh`, installation de rustup (stable) et de Node 24, `cargo install --locked cargo-deb@3.8.0`, `cargo xtask package --format deb`, `docker cp` du `.deb` vers `target/package/docker/<version>/` (dossier créé par l'hôte, propriétaire l'utilisateur), puis `verify-deb.sh` dans un second conteneur `ubuntu:<version>` propre ; suppression des conteneurs à la sortie (`trap`), même en échec.
- Modify: `BUILD.md` (une section courte : essai local d'un paquet Ubuntu par Docker).

**Interfaces:**
- Consumes: Tâche 1 (révision et nom du `.deb`).
- Produces: `packaging/ci/deb-build-deps.sh`, `packaging/ci/verify-deb.sh <deb>` utilisés tels quels par la Tâche 3.

- [ ] **Step 1:** écrire les trois scripts (`set -euo pipefail`, `shellcheck` propre s'il est installé).
- [ ] **Step 2:** `packaging/ci/docker-trial.sh 26.04` — attendu : paquet `target/package/docker/26.04/media-analyzer_0.7.0-1~ubuntu26.04_amd64.deb`, `verify-deb.sh` vert (`ldd` sans `not found`, `libavcodec.so.62`, `libwebkit2gtk-4.1`, pas de marqueur de crochet de test).
- [ ] **Step 3:** `packaging/ci/docker-trial.sh 24.04` — même chose avec `1~ubuntu24.04` et `libavcodec.so.60` (le job 24.04 passe lui aussi en conteneur à la Tâche 3).
- [ ] **Step 4: si la construction 26.04 échoue dans rsmpeg/bindgen** (structures vides `_address: u8`, comme Fedora 44 avec libclang 22) : installer une libclang plus ancienne disponible dans 26.04 et la désigner (`LIBCLANG_PATH`), par `MA_LIBCLANG` dans `deb-build-deps.sh` ; commenter la cause comme pour Fedora dans le workflow. Sinon, rien à épingler (le noter dans le rapport).
- [ ] **Step 5: Review Focus 1 et 2**, dans un conteneur `ubuntu:26.04` jetable : `dpkg --compare-versions 0.6.0-1 lt 0.7.0-1~ubuntu24.04 && dpkg --compare-versions 0.7.0-1~ubuntu24.04 lt 0.7.0-1~ubuntu26.04` vrai ; `apt-get install -y ./media-analyzer_0.7.0-1~ubuntu24.04_amd64.deb` échoue (dépendance non satisfaite). Ajouter ces deux contrôles à `docker-trial.sh` quand les deux paquets sont présents dans `target/package/docker/`.
- [ ] **Step 6: Review Focus 3 :** `git status --porcelain` vide hors fichiers de la tâche, `find . -user root -print -quit` vide, aucun conteneur `ma-trial-*` restant (`docker ps -a`).
- [ ] **Step 7: commit** `build(package): essai local des paquets Ubuntu dans Docker, scripts partagés avec la CI`.

### Task 3: workflow de tag à trois paquets, documentation

**Files:**
- Modify: `.github/workflows/ci.yml` (jobs `deb`, `verify-deb`, `release` ; commentaires d'en-tête)
- Modify: `docs/INSTALL.md`, `docs/versions/0.7.0.md`, `docs/05-feuille-de-route-mvp.md`

**Interfaces:**
- Consumes: `packaging/ci/deb-build-deps.sh`, `packaging/ci/verify-deb.sh <deb>` (Tâche 2), révision `.deb` (Tâche 1).

- [ ] **Step 1: job `deb` en matrice** `ubuntu: ["24.04", "26.04"]`, `runs-on: ubuntu-24.04`, `container: ubuntu:${{ matrix.ubuntu }}`, nom « Paquet deb (Ubuntu ${{ matrix.ubuntu }}) » ; dépendances par `packaging/ci/deb-build-deps.sh` ; artefact `pkg-deb-${{ matrix.ubuntu }}`. Garder `setup-node` 24, `dtolnay/rust-toolchain@stable`, `cargo-deb@3.8.0`.
- [ ] **Step 2: job `verify-deb` en matrice** identique, conteneur `ubuntu:${{ matrix.ubuntu }}`, télécharge `pkg-deb-${{ matrix.ubuntu }}`, appelle `packaging/ci/verify-deb.sh` (checkout du dépôt pour avoir le script). Le commentaire « à garder identiques » avec `verify-rpm` est mis à jour (la partie deb vit dans le script).
- [ ] **Step 3: job `release`** : `needs: [verify-deb, verify-rpm]` (la matrice entière) ; exige exactement un `.deb` `media-analyzer_${version}-1~ubuntu24.04_amd64.deb`, un `…-1~ubuntu26.04_amd64.deb` et un `.rpm`, sinon `::error::` qui liste ce qui a été trouvé ; `SHA256SUMS` et `gh release create` sur les trois.
- [ ] **Step 4: vérification statique** : `actionlint` s'il est disponible (sinon `docker run --rm -v "$PWD":/repo:ro -w /repo rhysd/actionlint:latest`), et `python3 -c 'import yaml,sys; yaml.safe_load(open(".github/workflows/ci.yml"))'` — sans erreur.
- [ ] **Step 5: docs** — INSTALL.md : Ubuntu 26.04 ajoutée, quel fichier choisir selon `lsb_release -rs` / `VERSION_ID`, noms exacts, mise à niveau d'Ubuntu (réinstaller le paquet de la nouvelle version) ; notes 0.7.0 : paquets 24.04 et 26.04, arm abandonné ; docs/05 : Ubuntu 22.04 inscrite comme étape suivante (FFmpeg 4.4 sous le minimum de rsmpeg 0.18), arm retiré, libclang 26.04 si épinglée.
- [ ] **Step 6:** `cargo test -p xtask` vert (les tests d'identité et de doc parcourent aussi `packaging/`).
- [ ] **Step 7: commit** `ci(package): paquets Ubuntu 24.04 et 26.04 construits et vérifiés en conteneur`.
- [ ] **Step 8:** `cargo xtask ci` complet, vert (garde de charge du projet seulement).
