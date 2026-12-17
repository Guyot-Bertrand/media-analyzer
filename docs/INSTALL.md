# Installer Media Analyzer

Notice d'installation de la version 0.7.0 : analyseur de flux et de fichiers vidéo (MPEG-TS,
H.264, HEVC, MPEG-2 Video) qui s'ouvre dans une fenêtre de bureau. Le mode de la 0.6, servi en
local sur `127.0.0.1` et affiché dans le navigateur, reste disponible (`media-analyzer
--browser`, section 5).

Paquets publiés, x86_64 seulement :

| Système | Paquet |
|---|---|
| Ubuntu 22.04 | `media-analyzer_0.7.0_ubuntu22.04_amd64.deb` |
| Ubuntu 24.04 | `media-analyzer_0.7.0_ubuntu24.04_amd64.deb` |
| Ubuntu 26.04 | `media-analyzer_0.7.0_ubuntu26.04_amd64.deb` |
| Fedora 44 avec RPM Fusion | `media-analyzer-0.7.0-1.fc44.x86_64.rpm` |

Chaque `.deb` est construit pour une version d'Ubuntu (`ubuntu22.04`, `ubuntu24.04` ou
`ubuntu26.04` dans son nom) et ne vaut que pour elle : les paquets 24.04 et 26.04 dépendent des
bibliothèques FFmpeg de leur version ; le paquet 22.04 embarque son propre FFmpeg (section 2).

**Fedora 45 n'est pas encore prise en charge** : elle livre FFmpeg 9, que la bibliothèque de
liaison FFmpeg utilisée (rsmpeg) ne gère pas encore. Le `.rpm` est construit pour une version de
Fedora (`fc44` dans son nom) et ne vaut que pour elle.

Construire depuis les sources : voir [BUILD.md](../BUILD.md).

## 1. Télécharger et vérifier

Sur la page des versions du dépôt
(<https://github.com/Guyot-Bertrand/media-analyzer/releases>), version `v0.7.0`, télécharger le
paquet de son système et le fichier `SHA256SUMS`, dans le même dossier. Puis, dans ce dossier :

```bash
sha256sum -c --ignore-missing SHA256SUMS
```

La ligne du paquet téléchargé doit finir par `OK` (`--ignore-missing` : les autres paquets n'ont
pas été téléchargés). Les paquets ne sont pas signés : la somme vérifie que le téléchargement est
intact, elle ne prouve pas son auteur.

## 2. Ubuntu 22.04, 24.04 et 26.04

1. Vérifier la version d'Ubuntu (imprime `22.04`, `24.04` ou `26.04`) :

   ```bash
   lsb_release -rs     # ou : . /etc/os-release; echo "$VERSION_ID"
   ```

2. Installer le paquet de cette version :

   | Version imprimée | Paquet |
   |---|---|
   | `22.04` | `media-analyzer_0.7.0_ubuntu22.04_amd64.deb` (FFmpeg 8 intégré) |
   | `24.04` | `media-analyzer_0.7.0_ubuntu24.04_amd64.deb` (FFmpeg 6) |
   | `26.04` | `media-analyzer_0.7.0_ubuntu26.04_amd64.deb` (FFmpeg 8) |

   ```bash
   sudo apt install ./media-analyzer_0.7.0_ubuntu22.04_amd64.deb    # Ubuntu 22.04
   sudo apt install ./media-analyzer_0.7.0_ubuntu24.04_amd64.deb    # Ubuntu 24.04
   sudo apt install ./media-analyzer_0.7.0_ubuntu26.04_amd64.deb    # Ubuntu 26.04
   ```

Le `./` est nécessaire : sans lui, `apt` cherche un paquet de ce nom dans les dépôts. `apt` installe
aussi les dépendances : bibliothèques FFmpeg et VA-API d'Ubuntu (24.04 et 26.04 ; VA-API seulement
pour 22.04), WebKitGTK 4.1 et GTK 3 (la fenêtre), `xdg-utils`. Le paquet d'une autre version
d'Ubuntu est refusé par `apt` (bibliothèques FFmpeg introuvables), sauf le paquet 22.04, qui
s'installe aussi sur 24.04 (ci-dessous).

**Ubuntu 22.04 : FFmpeg intégré.** Ubuntu 22.04 ne livre que FFmpeg 4.4, trop ancien pour Media
Analyzer. Son paquet contient donc un FFmpeg 8 réduit (décodeurs H.264, HEVC et MPEG-2 Video, avec
VA-API), lié dans le binaire `/usr/bin/media-analyzer` ; de FFmpeg, le paquet ne tire que les
bibliothèques VA-API d'Ubuntu (`libva2`, `libva-drm2`, `libdrm2`). Conséquences :

- les **correctifs de sécurité de FFmpeg ne viennent pas d'Ubuntu** : les mises à jour d'Ubuntu ne
  touchent pas ce FFmpeg. Ils arrivent avec les nouvelles versions de Media Analyzer, dont le
  FFmpeg intégré est remonté à chaque version : garder le paquet à jour (section 8) ;
- licence : ce FFmpeg est sous LGPL 2.1 ou ultérieure (ni `--enable-gpl` ni `--enable-nonfree`) ;
  l'avis, la version et l'adresse de sa source sont dans
  `/usr/share/doc/media-analyzer/copyright`. Pour utiliser un autre FFmpeg, reconstruire depuis
  les sources ([BUILD.md](../BUILD.md), « FFmpeg intégré »).

Le paquet 22.04 s'installe et fonctionne aussi sur Ubuntu 24.04 (constaté en conteneur : installation,
bibliothèques, démarrage du serveur). Sur 24.04, utiliser pourtant le paquet 24.04 : il suit le
FFmpeg d'Ubuntu et ses correctifs de sécurité.

**Mise à niveau d'Ubuntu** (22.04 vers 24.04, 24.04 vers 26.04) : après la mise à niveau, installer
le paquet de la nouvelle version d'Ubuntu, de la même version de Media Analyzer. Il remplace le
paquet installé : sa version Debian est plus récente pour `apt` (`0.7.0-1~ubuntu22.04` <
`0.7.0-1~ubuntu24.04` < `0.7.0-1~ubuntu26.04`). Le paquet 24.04 ne vaut plus sur 26.04 (il dépend
des bibliothèques FFmpeg 6, que 26.04 ne livre pas) ; le paquet 22.04 fonctionnerait encore sur
24.04, mais sans les correctifs de sécurité de FFmpeg d'Ubuntu (voir ci-dessus).

## 3. Fedora 44

Le FFmpeg de Fedora (`ffmpeg-free`) ne décode ni le H.264 ni le HEVC : le `.rpm` exige
`ffmpeg-libs` de **RPM Fusion** (dépôt « free »).

1. Vérifier la version de Fedora (doit imprimer `44`) :

   ```bash
   rpm -E %fedora
   ```

2. Activer RPM Fusion « free » (commande officielle, <https://rpmfusion.org/Configuration>) :

   ```bash
   sudo dnf install https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-$(rpm -E %fedora).noarch.rpm
   ```

3. Installer le paquet :

   ```bash
   sudo dnf install ./media-analyzer-0.7.0-1.fc44.x86_64.rpm
   ```

   Si `dnf` signale un conflit avec les bibliothèques FFmpeg de Fedora (paquets `*-free`, déjà
   installés), relancer avec `--allowerasing` : les bibliothèques de RPM Fusion les remplacent.

## 4. Lancer : la fenêtre

- **Lancer** : entrée « Media Analyzer » du menu des applications, ou `media-analyzer` dans un
  terminal. L'application s'ouvre dans sa propre fenêtre ; aucun port n'est ouvert, aucun
  navigateur n'est lancé.
- **Ouvrir un fichier** :
  - bouton « Ouvrir… » : dialogue d'ouverture du système ;
  - glisser-déposer un fichier dans la fenêtre (un dossier est refusé avec un message ; de
    plusieurs fichiers, le premier est ouvert et les autres sont signalés) ;
  - en ligne de commande : `media-analyzer chemin/du/fichier.ts` ;
  - depuis le gestionnaire de fichiers : clic droit sur un fichier MPEG-TS (`.ts`), « Ouvrir
    avec », « Media Analyzer » (l'entrée du menu déclare les types `video/mp2t`).
- **Une seule fenêtre** : si une fenêtre est déjà ouverte dans la session, un 2e
  `media-analyzer fichier.ts` (ou « Ouvrir avec ») lui passe le fichier, la met au premier plan
  et rend la main aussitôt ; aucun 2e moteur ne démarre.
- **Arrêter** : fermer la fenêtre, ou menu Fichier, « Quitter l'application ». Une indexation
  en cours est annulée et les bases temporaires sont retirées. Le programme s'arrête aussi
  proprement sur SIGTERM, SIGINT (Ctrl+C) et SIGHUP.
- **Pas d'affichage graphique** (session SSH sans X, serveur) : `media-analyzer` sort en erreur
  avec « aucun affichage (ni DISPLAY ni WAYLAND_DISPLAY) : la fenêtre ne peut pas s'ouvrir ;
  relancer avec media-analyzer --browser ». Utiliser alors le mode navigateur (section 5) ou le
  service (section 7).
- **Fenêtre blanche ou vide** (Wayland, avec certains pilotes graphiques : rendu DMA-BUF de
  WebKitGTK) : relancer avec

  ```bash
  WEBKIT_DISABLE_DMABUF_RENDERER=1 media-analyzer
  ```

  Le programme ne pose pas cette variable lui-même. Pour l'entrée du menu, copier
  `/usr/share/applications/media-analyzer.desktop` dans `~/.local/share/applications/` et y
  remplacer la ligne `Exec=` par `Exec=env WEBKIT_DISABLE_DMABUF_RENDERER=1 media-analyzer %f`.
  Si la fenêtre reste inutilisable : `media-analyzer --browser`.

Options et commandes :

| Commande | Effet |
|---|---|
| `media-analyzer` | Ouvre la fenêtre. |
| `media-analyzer FICHIER` | Ouvre la fenêtre sur `FICHIER` (ou le passe à la fenêtre ouverte). |
| `media-analyzer --browser` | Mode de la 0.6 : sert l'application sur 127.0.0.1 et ouvre le navigateur (section 5). |
| `media-analyzer --browser --no-browser` | Mode de la 0.6, sans ouvrir le navigateur. |
| `media-analyzer --browser --port 48000` | Mode de la 0.6 sur un autre port (l'emporte sur `launcher.toml`). |
| `media-analyzer url` | Imprime l'URL du mode navigateur et sort. |
| `media-analyzer url --with-token` | Jeton activé : imprime l'URL complète, jeton compris. |
| `media-analyzer serve` | Mode service : ne lance jamais le navigateur (section 7). |
| `media-analyzer --version` | Version et version de FFmpeg prise en charge. |

**Erreurs au lancement depuis le menu** (pas d'affichage, port occupé, `launcher.toml` invalide,
fichier du jeton refusé…) : sans terminal, le message s'affiche aussi en notification du bureau,
si `notify-send` est installé (paquet `libnotify-bin` sous Ubuntu, `libnotify` sous Fedora ;
recommandé par le paquet, souvent déjà présent sur un poste de bureau). La notification donne le
fichier et la ligne en cause, jamais le contenu d'un fichier (le jeton n'y figure pas) ; le
message complet s'obtient en lançant `media-analyzer` dans un terminal.

**Dossier de travail** : bases temporaires d'analyse dans `~/.cache/media-analyzer/work` (ou
`$XDG_CACHE_HOME/media-analyzer/work`), vidées à chaque démarrage. Si ce dossier est sur un
système de fichiers réseau (dossier personnel monté par NFS, par exemple), le programme se replie
sur le dossier local `/var/tmp/media-analyzer-<uid>/work` (`<uid>` : numéro de votre compte,
`id -u`) et le signale dans le journal de l'application.

## 5. Mode navigateur : `media-analyzer --browser`

Le mode de la 0.6, inchangé : le moteur est servi sur `127.0.0.1` et l'interface s'affiche dans
le navigateur par défaut, à l'adresse fixe, à mettre en favori :

```text
http://127.0.0.1:27820/media-analyzer/
```

Utiliser `127.0.0.1`, pas `localhost` : `http://localhost:27820/…` est refusé (protection
contre le rebinding DNS), avec le message « Utiliser http://127.0.0.1:27820/media-analyzer/
(pas localhost) ». Le dialogue natif et le glisser-déposer n'existent qu'en fenêtre ; le
navigateur garde la fenêtre « Ouvrir un fichier » intégrée.

- **Une seule instance par port** : un 2e `media-analyzer --browser` ouvre le navigateur sur
  l'instance qui tourne déjà (ou sur le service de session, section 7) et rend la main.
- **Un 2e onglet prend la main** : l'ancien onglet affiche « Application ouverte dans un autre
  onglet » et un bouton « Reprendre ici ».
- **Arrêter** : menu Fichier, « Quitter l'application » ; l'onglet affiche « Application
  arrêtée ». Depuis un terminal : Ctrl+C. Le programme s'arrête aussi proprement sur SIGTERM et
  SIGHUP (terminal fermé). « Quitter l'application » n'existe pas pour le service de session.

Port déjà pris par un autre programme : le démarrage échoue avec « port 27820 occupé par un autre
programme : choisir un autre port avec --port ou launcher.toml ». Il n'y a pas de port de repli
(l'adresse doit rester stable). Le port 27820 est hors de la plage des ports éphémères de Linux
(32768–60999) : une connexion sortante d'un autre programme ne le prend pas.

## 6. Réglages du mode navigateur : `launcher.toml` et jeton

Fichier `~/.config/media-analyzer/launcher.toml` (ou `$XDG_CONFIG_HOME/media-analyzer/`),
facultatif ; à créer à la main. Il ne vaut que pour `--browser`, `serve` et `url` : la fenêtre
n'ouvre aucun port et n'a pas de jeton. Valeurs par défaut :

```toml
port = 27820     # port d'écoute sur 127.0.0.1
token = false    # true : jeton exigé
```

Priorité du port : `--port`, puis `port`, puis 27820. Une clé inconnue ou une valeur invalide
arrête le démarrage avec un message qui cite le fichier. Les réglages sont lus au démarrage :
relancer l'application (ou le service) après une modification.

### Sans jeton (défaut)

Au démarrage, le programme le rappelle sur la sortie d'erreur : « jeton désactivé : tout compte
local de cette machine peut utiliser l'application ».

- **Ce qu'on perd** : tout compte local de la machine peut utiliser l'application, donc lire les
  fichiers que votre compte peut lire. Sur un poste à un seul utilisateur, cela ne change rien.
- **Ce qui reste protégé** : une page d'un autre site, ouverte dans le navigateur, ne peut pas
  utiliser l'application. Le serveur contrôle `Host` et `Origin`, refuse les requêtes d'un autre
  site (`Sec-Fetch-Site`), exige un en-tête propre à l'interface sur ses services et interdit
  l'affichage dans un cadre.

### Avec jeton (`token = true`)

Le jeton protège en plus des autres comptes locaux.

- Le jeton est lu dans `~/.config/media-analyzer/token`, créé au premier démarrage avec les droits
  0600. Son contenu peut être remplacé (caractères permis : `A-Z`, `a-z`, `0-9`, `.`, `_`, `~`,
  `-`) ; il n'est jamais régénéré. Si le fichier est lisible par le groupe ou les autres, le
  démarrage échoue et donne la commande qui corrige (`chmod 600 …`).
- L'URL devient `http://127.0.0.1:27820/media-analyzer/?token=<jeton>`. Le programme ne l'imprime
  pas au démarrage ; `media-analyzer url --with-token` l'imprime (à garder secrète ; favori).
- Au lancement, le navigateur reçoit une page de lancement privée
  (`$XDG_RUNTIME_DIR/media-analyzer/open.html`, droits 0600) qui redirige vers l'URL complète :
  le jeton ne passe jamais sur une ligne de commande, lisible par les autres comptes.
- **Navigateur en snap ou en flatpak** (le Firefox d'Ubuntu est un snap) : le navigateur confiné
  ne peut pas lire cette page de lancement. Contournement : imprimer l'URL avec
  `media-analyzer url --with-token`, l'ouvrir une fois dans le navigateur et la mettre en favori.

## 7. Service de session (facultatif)

L'unité utilisateur `/usr/lib/systemd/user/media-analyzer.service`
(`ExecStart=/usr/bin/media-analyzer serve`, `Restart=on-failure`) est installée **désactivée**.
Activée, elle démarre l'application à l'ouverture de session, sans navigateur, à la même adresse ;
`media-analyzer --browser` ouvre alors le navigateur sur elle (la fenêtre, elle, démarre son
propre moteur, sans port).

```bash
systemctl --user enable --now media-analyzer     # activer et démarrer
systemctl --user status media-analyzer           # état
systemctl --user restart media-analyzer          # relire launcher.toml
systemctl --user disable --now media-analyzer    # arrêter et désactiver
journalctl --user -u media-analyzer              # journal
```

Port déjà pris au démarrage du service : échec écrit dans le journal, sans port de repli. Le
service n'a pas d'entrée « Quitter l'application » : il s'arrête par `systemctl`.

**Consommation au repos** (mesurée le 2026-12-16) : mémoire résidente **50 Mo** (VmRSS 51 072 kio,
inchangée sur 5 min) et processeur moyen **0,02 %** d'un cœur (0,07 s de temps processeur en
300 s). Conditions : `media-analyzer serve` 0.6.0 (binaire release, FFmpeg 6), aucun onglet ni
fichier ouvert, relevés de `/proc/<pid>/status` et `/proc/<pid>/stat` 30 s après le démarrage puis
5 min plus tard ; Ubuntu 24.04, Intel Core i7-10710U, poste de bureau en usage ordinaire (charge
sur 1 min de 0,51 au début et de 0,02 à la fin). Le service est peu coûteux au repos.

## 8. Mettre à jour

Installer le nouveau paquet comme à la section 2 ou 3 (`apt install` / `dnf install` du nouveau
fichier, celui de sa version d'Ubuntu ou de Fedora). Une fenêtre déjà ouverte continue de
tourner avec l'ancienne version : la fermer, puis relancer. En mode navigateur, une instance déjà lancée sert déjà la nouvelle interface : l'onglet
affiche « L'application a été mise à jour : redémarrez-la pour utiliser la nouvelle version. »
Pour passer à la nouvelle version :

- **mode navigateur au premier plan** (`media-analyzer --browser`) : « Quitter l'application »
  (bouton du bandeau ou menu Fichier), ou Ctrl+C dans son terminal, puis relancer ;
- **service de session** : `systemctl --user restart media-analyzer`, puis recharger l'onglet.

## 9. Désinstaller

Désactiver d'abord le service s'il a été activé (`systemctl --user disable --now
media-analyzer`), puis :

```bash
sudo apt remove media-analyzer      # Ubuntu
sudo dnf remove media-analyzer      # Fedora
```

Les fichiers de votre compte restent ; les supprimer à la main au besoin :

- `~/.config/media-analyzer/` : `launcher.toml`, `token`, réglages de l'application
  (`settings.toml`) ;
- `~/.cache/media-analyzer/` : dossier de travail (bases temporaires, vidées à chaque
  démarrage) ; repli éventuel `/var/tmp/media-analyzer-<uid>/` (voir section 4).

## 10. Limites connues

- **Chemins qui ne sont pas de l'UTF-8 valide** : l'application transmet les chemins de
  fichier sous forme de texte UTF-8. Un nom de fichier dont les octets ne sont pas de l'UTF-8
  valide (rare : anciens noms en Latin-1, par exemple) arrive altéré (octets invalides remplacés
  par « � ») et l'ouverture échoue (fichier introuvable), quel que soit le chemin pris : bouton
  « Ouvrir… », glisser-déposer, `media-analyzer fichier` (fenêtre déjà ouverte ou non),
  « Ouvrir avec » ou mode `--browser`. Le seul contournement est de renommer le fichier avec un
  nom en UTF-8 (sans droit d'écriture sur son dossier : ouvrir un lien symbolique au nom UTF-8
  qui pointe vers lui). Les chemins UTF-8 (espaces, accents, apostrophes compris) ne sont pas
  concernés.
- La fenêtre suppose une session graphique (X11 ou Wayland) ; sinon, `--browser` (section 5).
