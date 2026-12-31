# Construire Media Analyzer

Plateformes : exécution sur **Ubuntu 24.04+**, et sur **Ubuntu 22.04** avec un FFmpeg intégré (§3, « FFmpeg intégré ») ; construction vérifiée aussi sur **Fedora**.

> **CI GitHub Actions** (`.github/workflows/ci.yml`) : paquets `.deb` (Ubuntu 22.04, 24.04 et 26.04, construits chacun dans un conteneur `ubuntu:<version>` ; 22.04 avec FFmpeg intégré) et `.rpm` (Fedora 44), vérifiés par une installation dans un conteneur propre puis publiés avec `SHA256SUMS` sur la page des versions, sans tests, déclenchée uniquement par un tag `v*` posé sur un commit de `main` (tag égal à la version du workspace). Les tests, la couverture et la traçabilité se lancent **en local** avec `cargo xtask ci`, avant de poser le tag.

## 1. Dépendances système

WebKitGTK 4.1 (`libwebkit2gtk-4.1-dev`, `libsoup-3.0-dev`, `libjavascriptcoregtk-4.1-dev` ;
Fedora : `webkit2gtk4.1-devel`, `libsoup3-devel`, `javascriptcoregtk4.1-devel`) est requis par
la fenêtre de bureau (crate `ma-desktop`, Tauri 2), donc par toute construction du workspace.

### Ubuntu 24.04+

```bash
sudo apt install -y build-essential curl wget file pkg-config clang libclang-dev mold \
  libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev \
  libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libavfilter-dev libavdevice-dev \
  libswresample-dev libva-dev
```

Même liste que `packaging/ci/deb-build-deps.sh` (CI et essai Docker), qui y ajoute `git` et
`ca-certificates` : modifier les deux ensemble.

### Fedora

Les décodeurs H.264/HEVC de FFmpeg ne sont pas dans `ffmpeg-free` : activer **RPM Fusion** (free) puis installer `ffmpeg-devel`.

```bash
sudo dnf install -y https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-$(rpm -E %fedora).noarch.rpm
sudo dnf install -y gcc gcc-c++ curl wget file pkgconf-pkg-config clang clang-devel mold \
  webkit2gtk4.1-devel gtk3-devel libsoup3-devel javascriptcoregtk4.1-devel \
  libxdo-devel openssl-devel libappindicator-gtk3-devel librsvg2-devel \
  ffmpeg-devel libva-devel
```

**Fedora 44** (toute construction de `ma-ffmpeg`, dont le paquet `.rpm` de `cargo xtask
package`) : installer aussi libclang 21 et la désigner à bindgen, comme la CI :

```bash
sudo dnf install -y clang21 clang21-libs        # clang21-libs seul ne suffit pas
export LIBCLANG_PATH=/usr/lib64/llvm21/lib64
cargo xtask package --format rpm
```

Pourquoi : rsmpeg 0.18 génère ses liaisons FFmpeg avec bindgen 0.71 (par rusty_ffmpeg 0.16.7) ;
avec libclang 22, le clang par défaut de Fedora 44, bindgen produit des structures vides
(`AVFormatContext { _address: u8 }`) et `ma-ffmpeg` ne compile plus. Avec libclang 21, les
liaisons sont complètes. À revoir à la prochaine version de rsmpeg. **Fedora 45** (FFmpeg 9,
libavcodec 63) n'est pas prise en charge tant que rsmpeg ne gère pas FFmpeg 9.

## 2. Rust et outils cargo

```bash
curl https://sh.rustup.rs -sSf | sh -s -- -y      # la version est fixée par rust-toolchain.toml
cargo install cargo-nextest cargo-llvm-cov cargo-deny --locked
```

Fuzzing des parseurs (facultatif ; sans nightly ou sans `cargo-fuzz`, `cargo xtask ci` affiche
`nightly absent : fuzzing court non exécuté` ou `cargo-fuzz absent : fuzzing court non exécuté`,
compile seulement les cibles sur la stable, `cargo check --manifest-path fuzz/Cargo.toml --bins
--locked`, et échoue si elles ne compilent pas) : `cargo-fuzz` demande la chaîne nightly,
installée à côté de la stable, sans changer la version par défaut du dépôt.

```bash
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked
```

`cargo xtask fuzz [--time <s>] [--target <nom>]… [--jobs <N>]` lance les cibles de `fuzz/` (600 s
chacune par défaut, toutes sans `--target`, qui se répète) sur le corpus accumulé dans
`fuzz/corpus/<cible>/` (ignoré par git). Les cibles sont d'abord construites une fois
(`cargo +nightly fuzz build` ; un échec arrête tout), puis lancées `N` à la fois (`--jobs`, de 1 à
8, 5 par défaut ; libFuzzer borne chacune à 2 Go). La sortie de chaque cible va dans
`target/fuzz-logs/<cible>.log` ; à la fin, une ligne par cible (durée, exécutions, exec/s,
couverture, code de retour). Une cible en faute n'arrête pas les autres : la commande échoue à la
fin et la nomme, avec sa sortie et son artefact. Ctrl+C arrête toutes les cibles lancées ; une
cible qui dépasse sa durée de 25 minutes est arrêtée. `cargo xtask ci` en lance 20 s chacune, 5 à
la fois, sur un dossier temporaire qui ne contient que les amorces (la durée de l'étape ne dépend
pas du corpus accumulé). Quand le corpus accumulé grossit (chargement long au démarrage d'un
fuzzing), le réduire aux entrées qui apportent de la couverture :

```bash
cargo +nightly fuzz cmin <cible>    # ex. ts_index ; réécrit fuzz/corpus/<cible>/
```

Un plantage laisse l'entrée dans
`fuzz/artifacts/<cible>/` (ignoré par git) : la corriger dans la crate, ajouter un test qui rejoue
l'entrée. Seuls les artefacts (`crash-`, `leak-`, `oom-`, `timeout-`) écrits pendant l'exécution
la font échouer ; ceux d'une session passée restent dans le dossier sans bloquer les suivantes.

## 3. Construire et vérifier

```bash
cargo build --workspace
cargo xtask ci          # formatage, clippy, rustdoc (-D warnings), licences, tests + couverture, traçabilité
cargo xtask ci --rust   # partie Rust seule (compilation, nextest sous couverture, fuzzing court, deny, doc)
cargo xtask ci --ui     # partie interface seule (étapes de `cargo xtask ui check`)
cargo xtask ci --rerun-failed   # seulement les tests en échec de la dernière passe
```

Une étape hors tests en échec (formatage, clippy, rustdoc, deny, corpus, filtres de nextest, seuil
de couverture, fuzzing court, types, lint, constructions) arrête la passe. Une étape de tests en
échec dont le fichier de résultats consigne les échecs la laisse continuer (nextest avec
`--ignore-run-fail` : le rapport lcov est produit quand même) : chaque partie lancée va au bout, et
la passe finit en échec, sans traçabilité. Chaque passe efface d'abord les fichiers de résultats de
ses parties, puis tient un témoin, `target/ci/last-pass.json` : pour la partie Rust et la partie
interface, le commit de la passe et son état (en cours, verte, tests en échec et leurs étapes, ou
arrêt sur une étape). Une passe complète repart d'un témoin vide. Une partie seule finit par la
traçabilité si la dernière passe de l'autre partie est verte au commit `HEAD`, sinon elle
l'annonce sans objet. `--release` (garde de livraison) n'est accepté que sur une passe complète.

`--rerun-failed` relance les tests en échec (nextest, Vitest et Playwright test par test ; les
fichiers `.e2e.ts` de la fenêtre en entier, `WebdriverIO` n'ayant pas de filtre par test fiable),
fusionne leurs nouveaux résultats dans les fichiers de la passe (`target/nextest/ci/junit.xml`,
`target/ui/*.json`), marque chaque partie qui n'a plus d'échec « relancée verte » (`rerun_passed`,
jamais `passed` : seule une passe rend une partie verte), puis recalcule la traçabilité quand
aucune partie n'a plus d'échec, et finit par « relance verte ≠ passe verte » avec les fichiers
changés depuis la passe. Sans test en échec à relancer, il ne fait rien (pas de traçabilité) et
échoue si `HEAD` ou l'arbre ont changé depuis la passe : aucun test n'a tourné sur ce code. Une
partie seule ne reprend pour la traçabilité que l'autre partie `passed` au commit `HEAD`. Chaque
passe et chaque relance effacent d'abord `target/trace/`, si bien qu'une matrice affichée est
toujours celle de la dernière trace lancée. Il est refusé, avec la commande à lancer, si le témoin manque ou montre une
partie non lancée, interrompue, arrêtée sur une étape hors tests, ou passée à un commit qui n'est ni
`HEAD` ni un de ses ancêtres. Les commits et changements faits depuis la passe sont permis (ce sont
les corrections) et listés ; mais rien d'autre n'est repassé : ni les étapes hors tests, ni les
tests qui passaient, ni le seuil de couverture (le lcov reste celui de la passe). La passe complète
reste due avant une fusion. Il suppose que la passe a construit ce qu'il utilise (pont,
application, `dist/`, corpus) ; les étapes d'interface se lancent sous `xvfb-run -a`.

### SQLite embarquée et dossier de travail

`ma-store` embarque SQLite (`rusqlite`, feature `bundled`) : elle est compilée par `cc` avec
`build-essential` (aucune SQLite système n'est utilisée ni requise). Le dossier de travail des bases
temporaires est `$MA_WORK_DIR`, sinon `$XDG_CACHE_HOME/media-analyzer/work`, sinon
`$HOME/.cache/media-analyzer/work` ; `cargo xtask ci` fixe `MA_WORK_DIR=<racine>/target/work` pour
les tests. Ce dossier doit être un vrai dossier (pas un lien symbolique) de l'utilisateur
courant, où les autres ne peuvent pas écrire (`mode & 0o002 == 0`). L'écriture du groupe n'est
admise que si toutes ces conditions tiennent :

- le groupe du dossier est le groupe effectif du processus, porte le nom de l'utilisateur, n'a
  aucun autre membre et n'est le groupe primaire d'aucun autre compte (`/etc/passwd`,
  `/etc/group`) ;
- le dossier n'a pas d'ACL d'accès (`system.posix_acl_access`) : avec une ACL, les bits du groupe
  ne montrent que le masque ;
- `/etc/nsswitch.conf` limite `passwd:`, `group:` et, si elle est présente, `initgroups:` aux
  sources `files` et `systemd` (une ligne par base, noms insensibles à la casse). `systemd`
  (userdb, utilisateurs dynamiques) est accepté sans être lu : ses déclarations ne s'écrivent que
  par root, hors du modèle de menace (un autre utilisateur local) ;
- `/etc/passwd` et `/etc/group` sont lisibles, en UTF-8 valide, et n'ont aucune ligne `+` ou `-`
  (compat NIS). Des comptes ou un `nsswitch.conf` illisibles valent refus.

C'est le cas d'un dossier en 0775 créé avec l'umask 002 d'Ubuntu, sur un poste sans annuaire. Sinon
l'ouverture est refusée (`store-workdir-unsafe`, motif `mode`, ou `accounts` quand les comptes,
l'ACL ou `nsswitch.conf` ne permettent pas de conclure) et les droits ne sont jamais corrigés. Sur un
poste LDAP ou sssd, ou avec une ACL, un dossier inscriptible par le groupe est donc refusé : retirer
l'écriture du groupe (`chmod g-w <dossier>`) ou fixer `MA_WORK_DIR` sur un dossier en 0700.

Seul le dossier lui-même est vérifié, pas ses ancêtres, et seulement à l'ouverture : un
`MA_WORK_DIR` sous un parent où un tiers peut écrire, sans bit sticky, n'est pas protégé. Les
dossiers absents sont créés en 0700. Le repli `/var/tmp/media-analyzer-<uid>/work`, pris quand le
dossier est sur un système de fichiers réseau, exige 0700 sur lui et son parent. `cargo xtask ci`
met `target/work` en 0700.

### Version de FFmpeg

La crate `ma-ffmpeg` se lie à la bibliothèque FFmpeg du système (rsmpeg, `link_system_ffmpeg`).
Sa feature doit correspondre à la version de libavcodec (`pkg-config --modversion libavcodec`) :

| libavcodec | FFmpeg | feature |
|---|---|---|
| 60 | 6.x (Ubuntu 24.04) | `ffmpeg6` (par défaut) |
| 61 | 7.x | `ffmpeg7` |
| 62 | 8.x | `ffmpeg8` |

`cargo xtask ci` la détecte et l'ajoute à toutes les commandes cargo (`--features ma-ffmpeg/<f>`).
À la main, hors FFmpeg 6 : `cargo build --workspace --features ma-ffmpeg/ffmpeg7`. Les features
sont cumulatives (`ffmpeg7` inclut `ffmpeg6`).

#### FFmpeg intégré (Ubuntu 22.04)

Ubuntu 22.04 n'a que FFmpeg 4.4 (libavcodec 58), trop ancien pour rsmpeg 0.18. Son paquet embarque
un FFmpeg 8 réduit, construit par `packaging/ci/build-ffmpeg.sh` et lié en statique : version
fixée, archive officielle de ffmpeg.org vérifiée par son empreinte SHA-256, LGPL (ni `--enable-gpl`
ni `--enable-nonfree`), composants limités à ceux du moteur (décodeurs H.264, HEVC et MPEG-2, leurs
parseurs et hwaccels VA-API, filtre `scale_vaapi`). Dépendances de construction en plus du §1, sans
les paquets `libav*-dev` : `nasm`, `libdrm-dev`, `xz-utils` (et `libva-dev`, `curl`, `pkg-config`).

```bash
packaging/ci/build-ffmpeg.sh /opt/ffmpeg   # préfixe dédié, hors de /usr ; idempotent
FFMPEG_PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig cargo xtask package
```

Avec `FFMPEG_PKG_CONFIG_PATH` posée, `cargo xtask package` lit la version de libavcodec dans ces
`.pc` (`PKG_CONFIG_PATH` = ce dossier ; 62 ⇒ `ffmpeg8`) et passe `FFMPEG_PKG_CONFIG_PATH` et
`FFMPEG_LINK_MODE=static` à la construction du binaire : rusty_ffmpeg lie alors les bibliothèques
FFmpeg en statique, et leurs dépendances du système (libva, libva-drm, libdrm) en
dynamique. Sans la variable, rien ne change (FFmpeg du système). Seul `cargo xtask package` pose
`FFMPEG_LINK_MODE` : pour `cargo xtask ci` ou des tests à la main, poser les deux variables, par
exemple `FFMPEG_PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig FFMPEG_LINK_MODE=static cargo test -p
ma-ffmpeg --features ma-ffmpeg/ffmpeg8`.

En CI (job `deb`, cellule 22.04 seulement), le workflow lance `build-ffmpeg.sh /opt/ffmpeg` après
`deb-build-deps.sh`, puis pose `FFMPEG_PKG_CONFIG_PATH` pour les étapes suivantes de cette cellule ;
les cellules 24.04 et 26.04 ne la voient jamais. `/opt/ffmpeg` est gardé par `actions/cache`, sous
une clé dérivée du contenu de `build-ffmpeg.sh` : modifier le script reconstruit FFmpeg. Le cache
d'un tag ne sert qu'aux relances de ses propres jobs (portée de `actions/cache`) : chaque nouveau
tag reconstruit FFmpeg.

**À chaque version de Media Analyzer**, remonter le FFmpeg intégré : ses correctifs de sécurité ne
viennent pas d'Ubuntu, seulement d'un nouveau paquet. Prendre la dernière 8.0.x publiée sur
<https://ffmpeg.org/releases/> (ou une branche plus récente que rsmpeg prend en charge), mettre à
jour `version` et `sha256` dans `packaging/ci/build-ffmpeg.sh` (empreinte calculée sur l'archive
`.tar.xz` officielle) et la version citée dans `packaging/copyright` (le test xtask
`copyright_names_the_embedded_ffmpeg` échoue sinon), puis rejouer
`packaging/ci/docker-trial.sh 22.04`. Le changement de comportement d'une version de FFmpeg à
l'autre n'est vu qu'ainsi : `cargo xtask ci` tourne sur le FFmpeg du poste.

### Décodage matériel dans les tests

Si un périphérique `/dev/dri/renderD*` existe, `cargo xtask ci` fixe `MA_REQUIRE_GPU=1` : les tests
VA-API échouent au lieu d'être sautés. Sans périphérique, ils affichent `VA-API absent : test non
exécuté`, et la couverture de `ma-ffmpeg` est affichée sans être bloquante (avertissement
`couverture de ma-ffmpeg non garantie : pas de VA-API`).

### Balayage des pertes d'un paquet (à la main)

`cargo nextest run -p ma-ts --test lost_pictures --run-ignored only any_lost_packet` retire un paquet
à chaque position des 60 premières images de trois vidéos (environ 7 min sur huit fils). La suite
ordinaire n'en lance qu'une partie ; à relancer après un changement de `crates/ma-ts/src/lost.rs`.

### ACL POSIX dans les tests

Un test de `ma-store` (`open_dir_check_reads_the_acl_of_the_descriptor`) pose une ACL POSIX sur un
dossier de `TMPDIR`. Si le système de fichiers de `TMPDIR` ne les prend pas en charge (tmpfs sans
ACL, montage `noacl`), il affiche `ACL POSIX non prises en charge dans … : test sauté`, sauf si
`MA_REQUIRE_ACL=1` : il échoue alors. `cargo xtask ci` fixe toujours `MA_REQUIRE_ACL=1` pour
l'étape des tests ; sur une machine dont `TMPDIR` n'a pas d'ACL, pointer `TMPDIR` vers un système
de fichiers qui en a (ext4, xfs, btrfs).

### Traitement vidéo VA-API (VPP)

La réduction et le recadrage sur le GPU (`scale_vaapi`) demandent l'entrypoint
`VAProfileNone : VAEntrypointVideoProc` (`vainfo`). Le pilote Intel libre d'Ubuntu
(`intel-media-va-driver`) ne l'a pas : installer `intel-media-va-driver-non-free` (multiverse) ;
sous Fedora, `intel-media-driver` de RPM Fusion nonfree. Sans VPP, le moteur reste en décodage
matériel mais lit la surface entière (`ConvertPath::VaapiMapped`). Les tests de `ma-ffmpeg` qui
demandent la VPP (dont PERF.XFER.01) affichent alors `VPP VA-API absente : test non exécuté`,
sauf si `MA_REQUIRE_VPP=1` (alors ils échouent). `cargo xtask ci` fixe `MA_REQUIRE_GPU=1` dès qu'un
périphérique existe, et `MA_REQUIRE_VPP=1` seulement si `vainfo` annonce `VAEntrypointVideoProc`
(`vainfo` absent : VPP non détectée) ; il affiche le mode retenu. Sans VPP, la couverture de
`ma-ffmpeg` n'est pas bloquante (avertissement).

### Contrat de l'interface et enregistrements du mock

Le contrat du moteur (`contract/engine-api.ts`, `contract/v1-names.txt`) et les enregistrements
du mock de l'interface (`contract/recordings/`) sont décrits dans `contract/README.md` :

```bash
MA_BLESS=1 cargo nextest run -p ma-engine contract   # régénère contract/engine-api.ts
cargo xtask mock record                              # réenregistre contract/recordings/
cargo xtask mock record --check                      # compare sans écrire (échoue sur un écart)
```

`cargo xtask mock record [--check] [--only <nom>] [--out <dossier>]` lance l'exemple
`record_mock` de `ma-engine` en `--release` avec la feature de `ma-ffmpeg` qui correspond à la
libavcodec du système, sur le corpus généré (`cargo xtask corpus gen`).

### Interface (`app/`, M6a)

L'interface est une application React/TypeScript (Vite) dans `app/`, qui importe le contrat
`contract/engine-api.ts` tel quel. En M6a, elle tourne dans un navigateur, branchée au vrai moteur
par le pont local de développement `ma-bridge` (127.0.0.1, jeton, un seul client ; jamais livré).
Elle demande **Node 24** (`"engines": { "node": ">=24" }`) et npm :

```bash
cd app && npm ci                       # paquets de l'interface (package-lock.json)
npx playwright install chromium        # navigateur des tests Playwright (une fois)
cd ..
cargo xtask ui serve --release         # construit le pont (release) et l'application, imprime l'URL à ouvrir
cargo xtask ui serve --dev             # idem avec le serveur Vite (rechargement à chaud)
cargo xtask ui check                   # étapes de l'interface de la CI, seules
```

`cargo xtask ui serve` construit `ma-bridge` (feature `ma-ffmpeg/<f>` de la libavcodec du
système) et `app/dist/`, lance le pont et imprime `URL: http://127.0.0.1:<port>/media-analyzer/?token=…` :
ouvrir cette URL dans un navigateur, puis un fichier par « Ouvrir… » (chemin sur la machine du
pont). Ctrl+C arrête le pont (et Vite avec `--dev`). `--port N` fixe le port.

`cargo xtask ci` (et `cargo xtask ui check`) passe les étapes de l'interface après les tests Rust
et le fuzzing court, avant la traçabilité : `npm ci`, types (`tsc`), lint (`eslint`), licences npm
(`npm run licenses`), Vitest, construction `dist-mock/` et Playwright sur le mock d'enregistrements,
construction du pont du banc (`target/e2e`, feature `ma-bridge/test-hooks`, jamais celui de
`serve`) et de `dist/` (contrôlée : ni mock ni enregistrements), puis Playwright sur le pont (un
pont par fichier de test, corpus généré `$MA_CORPUS_DIR` ; IMG.GRID.01 lit aussi le corpus public).
Navigateurs de Playwright absents : l'étape échoue en citant `npx playwright install chromium`.
Viennent ensuite les tests bout en bout de la fenêtre (« bout en bout Tauri », `npm run e2e:tauri`,
WebdriverIO sous `xvfb-run -a`) : `media-analyzer` construit avec la feature `test-hooks` de `ma-app`
dans `target/e2e` (jamais livré), une instance par fichier de `app/tests/tauri/` sur `dist/` et le
corpus généré. `xvfb-run`, `tauri-driver`, `WebKitWebDriver` ou `dbus-daemon` absent : l'étape
échoue en les nommant (§4).
Résultats JSON dans `target/ui/` (Vitest, Playwright mock et pont ; `tauri-e2e.json` au niveau
`e2e`), lus par la traçabilité.

### Paquets

`cargo xtask package` construit le paquet du binaire livré `media-analyzer` (crate `ma-app`) :
`.deb` sur Ubuntu/Debian, `.rpm` sur Fedora. Outils (une fois, dans `~/.cargo`) :

```bash
cargo install cargo-deb cargo-generate-rpm --locked
cargo xtask package                    # format d'après /etc/os-release (ID, ID_LIKE)
cargo xtask package --format rpm       # format imposé
cargo xtask package --out /tmp/paquets # dossier de sortie (défaut : target/package/)
```

La commande enchaîne `npm ci` et `npm run build` dans `app/`, `cargo build --release -p ma-app
--features ma-ffmpeg/<f>` (feature de la libavcodec du système, comme `cargo xtask ci`, ou du
FFmpeg intégré lié en statique, §3 « FFmpeg intégré » ; sans `test-hooks`) avec
`MA_APP_DIR=/usr/share/media-analyzer/app` (dossier de l'interface fixé dans le binaire,
`--static` l'emporte) et `--config "target.'cfg(all())'.rustflags = [...]"` : deux
`--remap-path-prefix`, `$HOME` vers `~` puis la racine du dépôt vers `.` (pas de chemin de la
machine de construction dans le binaire ; joints aux `rustflags` de `.cargo/config.toml`, là où
`RUSTFLAGS` les remplacerait), puis `cargo deb` ou, pour le `.rpm`, une copie du binaire
débarrassée de ses symboles (`target/package/stage/`) et `cargo generate-rpm`, et imprime le chemin
du paquet : `media-analyzer_<version>_ubuntu<VERSION_ID>_amd64.deb` sur Ubuntu (version Debian
`<version>-1~ubuntu<VERSION_ID>` ; le fichier écrit par cargo-deb est renommé, une page de version
GitHub renommant elle-même un nom qui a un `~`), `media-analyzer_<version>-1_amd64.deb` ailleurs, ou
`media-analyzer-<version>-1.fc<N>.x86_64.rpm` (`<N>` : `VERSION_ID` de Fedora ; `1` ailleurs, paquet
d'essai). x86_64 seulement : toute autre architecture est refusée. Réseau requis (`npm ci`, cargo).
Outil absent : la commande échoue en citant `cargo install … --locked`.

Contenu (`crates/ma-app/Cargo.toml`, `[package.metadata.deb]` et `[package.metadata.generate-rpm]`,
fichiers de `packaging/`) : `/usr/bin/media-analyzer`, `/usr/share/media-analyzer/app/`,
`/usr/share/applications/media-analyzer.desktop`,
`/usr/share/icons/hicolor/scalable/apps/media-analyzer.svg`,
`/usr/share/doc/media-analyzer/{README,copyright}` ; un script d'après installation (`packaging/postinst`
pour le `.deb`, `post_install_script` pour le `.rpm`) retire l'activation globale du service de la
0.7.0 ; le `.rpm` retire aussi ses dossiers à la
désinstallation (`/usr/share/media-analyzer/`, `app/`, `app/assets/`,
`/usr/share/doc/media-analyzer/` : `post_uninstall_script`, les entrées `dir = true` de
cargo-generate-rpm 0.21.1 échouant).
Dépendances : bibliothèques détectées (`$auto` de cargo-deb, `auto-req` de cargo-generate-rpm :
FFmpeg, VA-API, WebKitGTK 4.1, GTK 3), `xdg-utils` (`--browser`) et `ca-certificates`
(autorités du système, lues par rustls pour les URL HTTPS) ; le `.rpm` exige aussi
`ffmpeg-libs` de RPM Fusion. Recommandé (facultatif) : `libnotify-bin` (`.deb`) ou `libnotify`
(`.rpm`), dont `notify-send` montre en notification les erreurs d'un lancement depuis le menu
des applications. Un `.rpm` construit hors Fedora n'est pas installable (bibliothèques
et feature FFmpeg de la machine de construction) : il ne sert qu'à vérifier la structure.

#### Essai local d'un paquet Ubuntu dans Docker

```bash
packaging/ci/docker-trial.sh 26.04     # ou 24.04, 22.04 ; Docker sans sudo (groupe docker)
```

Construit le `.deb` dans un conteneur `ubuntu:<version>` comme la CI, avec les scripts qu'elle
partage : `packaging/ci/deb-build-deps.sh` (dépendances du §1, plus `git` et `ca-certificates`),
rustup (stable), Node 24, `cargo-deb` 3.8.0, `cargo xtask package --format deb` (sur 22.04,
FFmpeg d'abord construit par `build-ffmpeg.sh /opt/ffmpeg` et `FFMPEG_PKG_CONFIG_PATH` posée) ;
puis l'installe et le vérifie dans un second conteneur propre avec `packaging/ci/verify-deb.sh <paquet.deb>`
(`ldd` complet, WebKitGTK 4.1 lié, FFmpeg du système lié ou, pour 22.04, aucune `libav*` et
FFmpeg intégré dans le binaire, pas de crochets de test, `.desktop`, aucun fichier systemd et
retrait par l'installation d'un lien d'activation laissé par une 0.7.0, `media-analyzer --browser
--no-browser` sur un port libre avec son jeton de session). Le conteneur reçoit une copie de `HEAD`
(`git archive` : **les modifications non commitées sont ignorées**) et rien n'est monté depuis
l'hôte ; le paquet sort par `docker cp` dans `target/package/docker/<version>/`. Quand au moins
deux paquets Ubuntu y sont, l'essai vérifie aussi l'ordre des versions (`0.6.0-1` <
`…-1~ubuntu22.04` < `…-1~ubuntu24.04` < `…-1~ubuntu26.04`), que le paquet 24.04 est refusé par
une 26.04 (code 100 d'apt, `libavcodec60` non satisfaite) et constate, sans exigence, ce que fait
le paquet 22.04 sur une 24.04 (journal `target/package/docker/22.04/cross-2404.log`). Les
conteneurs `ma-trial-<version>-<pid>-*` sont supprimés à la sortie. Compter une construction release complète (Tauri, FFmpeg) par essai.
Miroir apt lent : `MA_UBUNTU_MIRROR=http://fr.archive.ubuntu.com/ubuntu packaging/ci/docker-trial.sh
26.04` fait pointer apt (archive et sécurité) des conteneurs de l'essai vers ce miroir ; la CI
n'en tient pas compte.

### Mesures et livraison

Les exigences de niveau `measure` (`requirements/`, aujourd'hui PERF.OPEN.01, PERF.SEEK.01,
PERF.STEP.01, PERF.STEP.02, PERF.XFER.01, PERF.MEM.01, PERF.NET.01, PERF.JOB.01, RPT.SCALE.01) se
prouvent par une mesure locale, liée au commit, que `cargo xtask ci` ne lance jamais (trop longue,
sensible à la charge du poste) :

```bash
cargo xtask measure                         # toutes, fenêtre sous Xvfb
cargo xtask measure --only PERF.SEEK.01     # une exigence, réunie aux résultats du même commit
cargo xtask measure --screen real --real-screen-consent   # écran réel : accord du porteur exigé
```

La commande construit `app/dist` (`npm ci`, `npm run build`) et le binaire de mesure (release,
crochets de test, `target/measure/`), puis lance le banc de la fenêtre
(`app/tests/tauri/measure.e2e.ts`, garde de charge, jamais de reprise) sous Xvfb
(`npm run e2e:tauri`, `MA_MEASURE_SCREEN` et `WAYLAND_DISPLAY` retirés) ou, avec `--screen real`,
sur l'écran réel (`npm run measure:screen`). Sans `--real-screen-consent`, `--screen real` est
refusé : une série sur l'écran du porteur ne se lance qu'avec son accord, donné pour cette série.
Tests du banc lancés (`MA_MEASURE_GREP`) : `@uhd` (parcours de `uhd_big` dans les conditions des
campagnes précédentes : pas, sauts, mémoire ; puis ouverture à cache froid du fichier, application
déjà lancée, saut au-delà de l'index, réponse pendant les tâches de fond, annulation, transferts),
`@scale` (rapport de `tr_flood_5m`, 5 M de messages, application relancée : moteur neuf), `@nfs`
(partage NFS), `@software` (passe en décodage logiciel, en dernier : réglage `video.hw_decode = off`
ajouté aux réglages de la session, application relancée, puis réponse pendant l'indexation et les
analyses de `uhd_big` ouvert à cache froid du fichier, comme la passe matérielle (plus de 1 % résident :
critères manquants), et 100 sauts de même graine ; résultats à part, `window-software.json`) ; tous
sans `--only`, `@uhd` et `@software` avec `--only PERF.SEEK.01` ou `--only PERF.JOB.01` (ces deux
exigences ont des critères en décodage logiciel). Durée d'une campagne complète sous Xvfb sur le
poste de développement (2026-12-19) : environ 20 min de banc, dont 16 min de passe matérielle
(`@uhd` et `@scale`) et 3 à 4 min de passe logicielle, plus les attentes de la garde de charge (au
plus 30 min par série) et la construction (quelques secondes en cache, une dizaine de minutes à
froid) ; `@nfs`, jamais exécuté jusqu'ici, en ajoute (estimé 5 à 10 min). Prérequis : `uhd_big` et `tr_flood_5m` (`cargo xtask corpus gen --big` : environ 4 Go et
0,8 Go, plus 0,8 Go pour `ts_cbr25_loop`, sa source) et les outils des tests de la fenêtre (§4).
Limite : 6 h (`timeout`).

**Départ au calme** (décision du porteur, 2026-12-31) : tout est construit avant le banc de la fenêtre, bancs du
moteur compris, puis l'outil attend une charge à 1 min sous 1,5, au plus 15 min ; passé ce délai il mesure quand même.
La charge et l'attente sont imprimées ; chaque série garde aussi sa charge de départ.

PERF.LOST.01 et PERF.TIMING.01 comparent l'indexation de `mpts_long` à celle d'une version de référence :
7b1e0ce9 pour la première, 4ccc8386 pour la seconde. L'outil extrait les sources de ces commits (l'historique git
doit les contenir), construit chaque version de la même façon et la relie dans huit ordres de sections
(`mold --shuffle-sections`, graines 1 à 8) : la seule place des fonctions dans le binaire change la durée de
plusieurs %, plus que le seuil de 2 %. Six tours alternés, chaque disposition de chaque version une fois par tour ;
le rapport est celui des moyennes, sur les huit dispositions, de leurs médianes. L'intervalle à 95 % et l'écart entre
dispositions sont imprimés et gardés dans `target/measure/raw/timing/timing.json`. Environ 11 min pour les deux
exigences, sans les constructions. Dossier de construction : `target/measure/index-layouts`.

PERF.NET.01 se mesure sur un partage NFS à 5 ms de latence monté par
`packaging/ci/nfs-latency.sh` (`up`, puis `down` même en échec : démontage, conteneur arrêté) :
serveur NFSv4 dans un conteneur Docker local (image publique `itsthenetwork/nfs-server-alpine:12`,
épinglée par empreinte, `--privileged`, aucun fichier du porteur hors du corpus) sur un réseau Docker
dédié d'adresse fixe (`10.250.250.0/29`, serveur `10.250.250.2`, hors des plages automatiques de
Docker ; message clair, code 1, si un autre réseau l'occupe), latence posée dans le conteneur
(`tc … netem`), montage en lecture seule et `soft` dans `target/measure-nfs/mnt`. Le montage se fait
sans `sudo`, par `mount target/measure-nfs/mnt` : il lit source, type et options dans une ligne
`user,noauto` de `/etc/fstab`, à ajouter une fois par le porteur (`cargo xtask measure
--nfs-fstab-line` l'imprime, avec le chemin absolu du dépôt ; le script l'imprime aussi quand elle
manque) :

```
10.250.250.2:/ <dépôt>/target/measure-nfs/mnt nfs4 vers=4.2,proto=tcp,port=2049,ro,soft,timeo=50,retrans=2,user,noauto 0 0
```

Un seul état à la fois : `up` refuse un état tenu par un processus vivant (`owner.pid`) ; celui d'une
mesure tuée est démonté et retiré au lancement suivant. Le script ne lance jamais `sudo` ni ne
demande de mot de passe : si le module noyau `nfsd` (ou `sch_netem`) manque (`sudo modprobe nfsd
sch_netem`) ou si la ligne fstab manque, il imprime ce que le porteur doit faire et PERF.NET.01 est
`missing`.

Résultats : `target/measure/results.json`, `{ commit, dirty, date, host: { cpu, gpu, screen },
uhdMode: { hardware_pass, software_pass }, results: [{ req, name, value, unit, threshold, verdict }] }`
(`uhdMode` : décodage relevé sur `uhd_big` par chaque passe lancée), un résultat par critère ; les
critères de la passe logicielle finissent par « (décodage logiciel) » et sont `missing` si elle n'a
pas tourné ou n'a pas décodé en logiciel ; `verdict`
vaut `passed` (sous le seuil, strict), `failed`, `published` (critère sans seuil : valeur publiée)
ou `missing` (pas de banc, série absente ou incomplète, décodage matériel non obtenu : jamais une
réussite). `host` ne contient ni nom d'utilisateur, ni nom de machine, ni chemin personnel. La
commande échoue si un critère n'est pas tenu.

**Validité** : un résultat vaut pour son commit. Il reste valable si les changements suivants (commits,
modifications non commitées, fichiers non suivis) ne touchent que `docs/`, les statuts et
commentaires de `requirements/` (un critère, un seuil ou un niveau changé l'invalide), ou les
fichiers de version (`Cargo.toml`, `Cargo.lock`, `fuzz/Cargo.lock`, `app/package.json`,
`app/package-lock.json`, `crates/ma-app/tests/launcher.rs` : liste de
`xtask/src/measure.rs`, `VERSION_FILES`), où seule la version du workspace change. Une mesure
prise sur une copie de travail modifiée (`dirty`) ne vaut jamais preuve.

**Garde de livraison** : `cargo xtask ci --release` (et `cargo xtask trace --release`) lit ce
fichier sans lancer de mesure et refuse la version, en nommant l'exigence, si une exigence du lot
courant n'est pas `implemented`, si un niveau de test manque, ou si une mesure manque, a échoué, est
`missing`, est `published` alors que le critère a un seuil, ou ne vaut pas pour l'état du dépôt.
Sans `--release`, les mesures ne font jamais échouer.

**Procédure de version** :

1. Copie de travail propre, `cargo xtask ci` vert ; `README.md` et les notes de version à jour
   (`README.md` n'est pas un fichier de version : le changer après la mesure l'invaliderait).
2. Accord du porteur, puis `cargo xtask measure --screen real --real-screen-consent` (ou sous Xvfb
   si la version ne demande pas l'écran réel) ; aucun seuil changé sans décision du porteur.
3. Exigences tenues passées à `implemented`, compte rendu dans `docs/`, numéro de version dans les
   fichiers de version ; commit.
4. `cargo xtask ci --release` vert.
5. Fusion dans `main`, puis tag `v<version>` (égal à la version du workspace) sur ce commit et push
   du tag, qui déclenche la construction des paquets (CI GitHub Actions, sans tests ni mesures).

## 4. Outils de test uniquement (non requis pour construire)

- **TSDuck** (oracle TS ; version de référence 3.45) : paquet `.deb` / `.rpm` des releases https://github.com/tsduck/tsduck/releases. Outils et plugins utilisés : `tsanalyze --json` (débits par PID, débit du multiplex) ; `tsp` avec les plugins `continuity` (discontinuités de compteur), `pcrverify` (gigue des PCR), `pcrextract` (PCR et PTS), `filter` et `count` (paquets TEI par PID) ; chaque chaîne `tsp` commence par `count --total --tag lus` : un oracle échoue si TSDuck n'a pas lu tout le fichier (il s'arrête au premier octet de synchro faux et ne lit pas les paquets de 208 octets) ou si sa sortie n'a pas la ligne attendue ; la génération du corpus (`ts_cbr25`) appelle aussi `tsanalyze`. **Requis par `cargo xtask ci`** : les tests qui l'utilisent échouent s'il est absent (« TSDuck absent : voir BUILD.md §4 »).
- **strace** (`sudo apt install strace` ; `sudo dnf install -y strace`) : relève les fichiers ouverts et les connexions de FFmpeg quand il lit une copie locale HLS ou DASH (tests de M8g). Le noyau doit permettre de tracer un processus enfant (`kernel.yama.ptrace_scope` à 0 ou 1). **Requis par `cargo xtask ci`** à partir de M8g.
- **Corpus privé** (fichiers `.ts` réels, jamais versionnés) : à déposer dans `corpus/private/` (git-ignoré, voir son `README.md`) ou dans le dossier désigné par `MA_CORPUS_PRIVATE`. Sans fichier, les tests concernés affichent « corpus privé absent : test non exécuté » et passent. Si `MA_CORPUS_PRIVATE` est défini, son dossier doit être lisible et contenir au moins un `.ts` : sinon les tests concernés échouent en citant le chemin.
- **Tests d'interface de bout en bout** : `webkit2gtk-driver` (Ubuntu) / `webkit2gtk4.1` fournit `WebKitWebDriver` (Fedora), `xvfb` / `xorg-x11-server-Xvfb`, `cargo install tauri-driver --locked` ; `dbus-daemon` (paquet `dbus`). **Requis par `cargo xtask ci`** (étape « bout en bout Tauri »).
- **Banc interface du transport d'image** (`tools/transport-bench`, hors workspace et hors CI) : Node 24 et npm en plus des outils ci-dessus ; `cd tools/transport-bench && npm ci && npm run tauri build`, puis `npm run e2e -- --spec e2e/transport.e2e.ts [--smoke] [--release] [--native]` (voir son `README.md`). Résultats dans `target/bench/ui-*.json`.
- **Corpus généré** (`cargo xtask corpus gen`, `--big` pour `uhd_big`, ≥ 4 Go, et `mpts_long`, 6 programmes de 1 h, environ 1,6 Go et une demi-heure environ) : `ffmpeg` et `ffprobe` avec `libx264` et `libx265` (`sudo apt install ffmpeg` ; sous Fedora, `sudo dnf install -y ffmpeg` depuis RPM Fusion, le paquet `ffmpeg-free` n'ayant pas ces encodeurs). Les fichiers vont dans `$MA_CORPUS_DIR` (défaut `corpus/generated` du dépôt, ignoré par git). La génération est idempotente : après un ajout au manifeste (ex. `h264_size_change`, lot `fix/dette-post-m5`), relancer `cargo xtask corpus gen` sur un corpus déjà généré crée les fichiers manquants (un test qui lit un fichier absent échoue en le disant). `cargo xtask corpus gen --only <nom>` (répétable) ne traite que ces entrées (leurs sources doivent être présentes) ; `cargo xtask corpus check [--only <nom>]` revérifie les fichiers présents comme à la génération (empreintes, pistes et structure des entrées MP4, attendus TR 101 290). **Empreintes et version de l'encodeur** : les entrées à `fingerprint` du manifeste (`ts_tr`, `ts_cbr25`, `ts_cbr25_loop`, entrées ISO BMFF `mp4_*`, `mov_*`, `fmp4_*`, `frag_lone`, `conf_level*`) sont des sorties de FFmpeg/x264/x265 (directes ou dérivées), relevées avec FFmpeg 6.1.1 ; avec une autre version, la génération s'arrête sur « source modifiée ». `cargo xtask corpus gen --update-fingerprints [--only <nom>] [--big]` régénère alors ces entrées (même présentes), vérifie tout le reste comme d'habitude (structure, pistes, attendus des fichiers dérivés) et, seulement si tout passe, réécrit leurs empreintes dans `corpus/manifest.toml` (à relire puis versionner).
- **Corpus de conformité public** (`cargo xtask corpus fetch`, décision D9) : flux des suites de conformité ITU-T H.264.1 et H.265.1 listés dans `corpus/public.toml` (URL de l'archive officielle, SHA-256 de l'archive et du flux, catégories couvertes). Requiert `curl` et `unzip` (`sudo apt install curl unzip` ; `sudo dnf install -y curl unzip`). Environ 213 Mo téléchargés une fois, 25 Mo gardés : seul le flux extrait reste, dans `$MA_CORPUS_PUBLIC` (défaut `corpus/public` du dépôt, ignoré par git) ; une empreinte qui ne correspond plus fait échouer le téléchargement. Options : `--only <nom>`, `--out <dossier>`, `--record` (relève les empreintes d'un nouveau flux dans le manifeste, écrit après chaque flux ; refusé pour un flux dont les empreintes sont déjà figées), `--force-record` (relève en remplaçant des empreintes figées). Le flux extrait est plafonné à 64 Mio. Sans ces flux, les tests `conformance` de `ma-h264` et `ma-h265` échouent (« corpus public absent : lancer cargo xtask corpus fetch »).
- **Corpus et arbres de travail git** (`git worktree`) : les corpus par défaut sont ceux de l'extraction (`<extraction>/corpus/generated` et `<extraction>/corpus/public`), vides dans un nouvel arbre de travail ; y exporter `MA_CORPUS_DIR` et `MA_CORPUS_PUBLIC` vers les dossiers de l'extraction principale (ex. `export MA_CORPUS_DIR=<principale>/corpus/generated MA_CORPUS_PUBLIC=<principale>/corpus/public`), ou y créer des liens symboliques `corpus/generated` et `corpus/public` vers eux.
- **Décodage matériel** : `vainfo` pour vérifier VA-API
