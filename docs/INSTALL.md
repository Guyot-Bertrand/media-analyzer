# Installer Media Analyzer

Notice d'installation de la version 0.10.0 : analyseur de flux et de fichiers vidéo (MPEG-TS,
MP4/MOV/fMP4, HLS, MPEG-DASH ; H.264, HEVC, MPEG-2 Video) qui s'ouvre dans une fenêtre de bureau.
Le mode de la 0.6, servi en local sur `127.0.0.1` et affiché dans le navigateur, reste disponible
(`media-analyzer --browser`, section 5).

Paquets publiés, x86_64 seulement :

| Système | Paquet |
|---|---|
| Ubuntu 22.04 | `media-analyzer_0.10.0_ubuntu22.04_amd64.deb` |
| Ubuntu 24.04 | `media-analyzer_0.10.0_ubuntu24.04_amd64.deb` |
| Ubuntu 26.04 | `media-analyzer_0.10.0_ubuntu26.04_amd64.deb` |
| Fedora 44 avec RPM Fusion | `media-analyzer-0.10.0-1.fc44.x86_64.rpm` |

Chaque `.deb` est construit pour une version d'Ubuntu (`ubuntu22.04`, `ubuntu24.04` ou
`ubuntu26.04` dans son nom) et ne vaut que pour elle : les paquets 24.04 et 26.04 dépendent des
bibliothèques FFmpeg de leur version ; le paquet 22.04 embarque son propre FFmpeg (section 2).

**Fedora 45 n'est pas encore prise en charge** : elle livre FFmpeg 9, que la bibliothèque de
liaison FFmpeg utilisée (rsmpeg) ne gère pas encore. Le `.rpm` est construit pour une version de
Fedora (`fc44` dans son nom) et ne vaut que pour elle.

Construire depuis les sources : voir [BUILD.md](../BUILD.md).

## 1. Télécharger et vérifier

Sur la page des versions du dépôt
(<https://github.com/Guyot-Bertrand/media-analyzer/releases>), version `v0.10.0`, télécharger le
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
   | `22.04` | `media-analyzer_0.10.0_ubuntu22.04_amd64.deb` (FFmpeg 8 intégré) |
   | `24.04` | `media-analyzer_0.10.0_ubuntu24.04_amd64.deb` (FFmpeg 6) |
   | `26.04` | `media-analyzer_0.10.0_ubuntu26.04_amd64.deb` (FFmpeg 8) |

   ```bash
   sudo apt install ./media-analyzer_0.10.0_ubuntu22.04_amd64.deb    # Ubuntu 22.04
   sudo apt install ./media-analyzer_0.10.0_ubuntu24.04_amd64.deb    # Ubuntu 24.04
   sudo apt install ./media-analyzer_0.10.0_ubuntu26.04_amd64.deb    # Ubuntu 26.04
   ```

Le `./` est nécessaire : sans lui, `apt` cherche un paquet de ce nom dans les dépôts. `apt` installe
aussi les dépendances : bibliothèques FFmpeg et VA-API d'Ubuntu (24.04 et 26.04 ; VA-API seulement
pour 22.04), WebKitGTK 4.1 et GTK 3 (la fenêtre), `xdg-utils`, `ca-certificates` (autorités
du système, pour les URL HTTPS, section 4). Le paquet d'une autre version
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
paquet installé : sa version Debian est plus récente pour `apt` (`0.10.0-1~ubuntu22.04` <
`0.10.0-1~ubuntu24.04` < `0.10.0-1~ubuntu26.04`). Le paquet 24.04 ne vaut plus sur 26.04 (il dépend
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
   sudo dnf install ./media-analyzer-0.10.0-1.fc44.x86_64.rpm
   ```

   Si `dnf` signale un conflit avec les bibliothèques FFmpeg de Fedora (paquets `*-free`, déjà
   installés), relancer avec `--allowerasing` : les bibliothèques de RPM Fusion les remplacent.

## 4. Lancer : la fenêtre

- **Lancer** : entrée « Media Analyzer » du menu des applications, ou `media-analyzer` dans un
  terminal. L'application s'ouvre dans sa propre fenêtre ; aucun port n'est ouvert, aucun
  navigateur n'est lancé.
- **Formats lus** :
  - MPEG-TS et TTS (paquets de 188, 192, 204 ou 208 octets, SPTS et MPTS : `.ts`, `.m2ts`, `.mts`,
    `.tts`, `.trp`) ;
  - flux élémentaires bruts H.264, HEVC, MPEG-2 Video (`.h264`, `.264`, `.avc`, `.h265`, `.265`,
    `.hevc`, `.m2v`, `.mpv`) ;
  - ISO BMFF : MP4, MOV, M4A, fMP4 et CMAF (`.mp4`, `.mov`, `.m4a`, `.m4v`, `.cmfv`, `.cmfa`),
    vidéo H.264 ou HEVC ; un fragment seul (`.m4s`) s'ouvre sans image, puis avec son segment
    d'initialisation (proposé s'il est dans le même dossier, ou désigné : Ctrl+I) ; l'onglet
    Boîtes montre l'arbre des boîtes ; un contenu chiffré (CENC) est signalé, ses images ne sont
    pas décodées ;
  - HLS par URL (ou playlist locale) : variantes en TS ou en fMP4/CMAF (`EXT-X-MAP`) ;
  - MPEG-DASH par URL (ou MPD local, `.mpd`) : segments fMP4 ou TS, tous les adressages
    (`SegmentTemplate`, `SegmentTimeline`, `SegmentList`, `SegmentBase`), plusieurs Period. Un MPD
    dynamique (direct) est lu une seule fois, avec un avertissement ; les éléments `xlink` sont
    signalés, pas résolus ; les Representations audio n'ouvrent que leur table des segments.
- **Ouvrir un fichier** :
  - bouton « Ouvrir… » : dialogue d'ouverture du système ;
  - glisser-déposer un fichier dans la fenêtre (un dossier est refusé avec un message ; de
    plusieurs fichiers, le premier est ouvert et les autres sont signalés) ;
  - en ligne de commande : `media-analyzer chemin/du/fichier.ts` ;
  - depuis le gestionnaire de fichiers : clic droit sur un fichier MPEG-TS (`.ts`), « Ouvrir
    avec », « Media Analyzer » (l'entrée du menu déclare les types `video/mp2t`).
- **Ouvrir une URL** (source HLS ou DASH, ou fichier TS ou MP4, servi en HTTP ou HTTPS) : menu Fichier,
  « Ouvrir une URL… » (Ctrl+U), ou le lien de l'écran d'accueil. Saisir l'adresse de la playlist
  maître ou d'une playlist média (`https://exemple.invalid/live/master.m3u8`, par exemple) ; l'arbre
  montre les variantes et les rendus du manifeste, et « Analyser » (ou un double-clic) analyse une
  variante. Un fichier (`https://exemple.invalid/media/essai.ts`) est lu par plages (`Range`) ; un
  serveur qui ne lit pas les plages ne sert qu'un fichier de 64 Mio au plus (lu d'un bloc, en
  mémoire) : au-delà, télécharger le fichier et l'ouvrir en local. Les analyses d'un fichier lu par
  plages doivent le relire en entier, donc le télécharger : elles attendent « Lancer », même avec le
  réglage « Toujours ». Cela vaut pour un TS ou un MP4 ; un flux élémentaire brut (H.264, HEVC, MPEG-2) en
  HTTP n'attend pas : ses analyses partent seules.
  Les segments téléchargés sont gardés dans le cache du dossier de travail (taille maximale :
  Réglages › Espace de travail). Pour un direct, les segments encore présents sur le serveur mais
  sortis de la playlist peuvent être reconstitués (Réglages › OTT) ; ils sont marqués
  « reconstitué » dans les onglets Segments et Manifeste.
- **Télécharger puis ouvrir** (case de « Ouvrir une URL ») : pour un contenu HLS ou DASH, une copie
  locale du manifeste et des segments choisis, dans l'espace de travail ou le dossier Téléchargements.
  La fenêtre montre le chemin complet du dossier avant de lancer. Voir « La copie locale » ci-dessous.
- **Identifiants dans l'URL** : une URL saisie avec un utilisateur et un mot de passe
  (`https://demo:motdepasse@exemple.invalid/live/master.m3u8`) ou un jeton dans sa chaîne de requête
  (URL signée) est montrée telle quelle partout (outil de diagnostic) : titre, arbre, messages,
  manifeste, copie, exports. Elle est gardée entière dans les fichiers récents et se rouvre sans
  ressaisie. Pour ne pas garder l'utilisateur et le mot de passe dans les récents, cocher Réglages ›
  Réseau, « Ne pas mémoriser les identifiants dans les récents » (la chaîne de requête reste
  gardée). Les journaux techniques les masquent.
- **HTTPS et certificats** : les certificats des serveurs sont vérifiés avec les autorités du
  système (paquet `ca-certificates`, dépendance du paquet). Pour un serveur de laboratoire signé
  par une autorité privée ou auto-signé, déclarer son fichier PEM dans Réglages › Réseau,
  « Fichier de CA ou certificat » (par exemple `/home/demo/labo-ca.pem`) : il s'ajoute aux
  autorités du système. En dernier recours, « Ignorer les erreurs de certificat » ouvre la
  connexion sans vérification ; chaque hôte ainsi ouvert est signalé dans le rapport et par une
  marque « Certificat ignoré » dans la barre d'état. Un certificat refusé donne le message
  « Certificat refusé : la connexion sécurisée n'a pas pu être vérifiée ».
- **Une seule fenêtre** : si une fenêtre est déjà ouverte dans la session, un 2e
  `media-analyzer fichier.ts` (ou « Ouvrir avec ») lui passe le fichier, la met au premier plan
  et rend la main aussitôt ; aucun 2e moteur ne démarre.
- **Arrêter** : fermer la fenêtre, ou menu Fichier, « Quitter l'application ». Une indexation
  en cours est annulée et les bases temporaires sont retirées. Le programme s'arrête aussi
  proprement sur SIGTERM, SIGINT (Ctrl+C) et SIGHUP.
- **Pas d'affichage graphique** (session SSH sans X, serveur) : `media-analyzer` sort en erreur
  avec « aucun affichage (ni DISPLAY ni WAYLAND_DISPLAY) : la fenêtre ne peut pas s'ouvrir ;
  relancer avec media-analyzer --browser ». Utiliser alors le mode navigateur (section 5).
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
| `media-analyzer --version` | Version et version de FFmpeg prise en charge. |

**Erreurs au lancement depuis le menu** (pas d'affichage, dossier de travail inutilisable…) : sans terminal, le message s'affiche aussi en notification du bureau,
si `notify-send` est installé (paquet `libnotify-bin` sous Ubuntu, `libnotify` sous Fedora ;
recommandé par le paquet, souvent déjà présent sur un poste de bureau). La notification donne le
fichier en cause, jamais le contenu d'un fichier (le jeton n'y figure pas) ; le
message complet s'obtient en lançant `media-analyzer` dans un terminal.

**Dossier de travail** : bases temporaires d'analyse dans `~/.cache/media-analyzer/work` (ou
`$XDG_CACHE_HOME/media-analyzer/work`), vidées à chaque démarrage. Si ce dossier est sur un
système de fichiers réseau (dossier personnel monté par NFS, par exemple), le programme se replie
sur le dossier local `/var/tmp/media-analyzer-<uid>/work` (`<uid>` : numéro de votre compte,
`id -u`) et le signale dans le journal de l'application.

### La copie locale d'un contenu HLS ou DASH

Chaque copie a son dossier, créé par l'application dans la destination choisie et nommé d'après le
serveur et la date locale du poste. Aucun nom ne vient du serveur :

```
exemple.invalid-2026-12-30/
  master.m3u8            manifeste réécrit, pour tout lecteur (index.m3u8 : playlist seule ; manifest.mpd : DASH)
  v1/ a1/ …              vidéos, audios… : seg-00001.m4s, init.mp4…
  origine/               manifestes reçus, octet pour octet
  correspondance.txt     nom local et adresse d'origine de chaque fichier
  .verrou                verrou et journal des fichiers écrits
```

- **Rouvrir** : ouvrir le manifeste de la copie. L'application analyse les manifestes reçus et trouve
  les fichiers par la table. Sans `correspondance.txt`, le manifeste réécrit s'ouvre comme un manifeste
  local ordinaire ; si la table est abîmée, la copie est refusée avec la raison.
- **Avant de partager une copie** : `correspondance.txt` contient les adresses entières, identifiants
  et jetons compris ; les manifestes, reçus ou réécrits, peuvent aussi en contenir.
- **Reprendre** : relancer la même adresse vers la même destination complète la copie. Les fichiers déjà
  là sont gardés, un choix plus large s'y ajoute, et un segment dont la taille a changé sur le serveur est
  remplacé. Si les manifestes ont changé, une nouvelle copie est faite : « -2 » le même jour, un nom à la
  nouvelle date sinon. Un MPD en direct donne toujours une nouvelle copie, de même qu'une adresse redirigée
  à chaque fois vers un autre serveur ou un autre chemin.
- **Playlist retirée du serveur** : une copie qui la contient ne peut plus être complétée. Le message la
  nomme ; déplacer cette copie ou choisir une autre destination pour en faire une nouvelle.
- **Fichiers étrangers** : un fichier à une place que l'application n'a pas écrite n'est ni remplacé ni
  supprimé ; il est nommé à la fin. À la place d'un fichier de la copie, il passe pour un fichier abîmé
  (point suivant) : ne rien ranger sous ces noms. `correspondance.txt` est réécrit à la fin de la copie,
  même si un autre programme l'a changé entre-temps.
- **Segment abîmé après la copie** (fichier tronqué, écrasé ou modifié par un autre programme, disque en
  défaut) : relancer la copie. S'il a changé de taille, il est téléchargé de nouveau et remplacé, et le
  bilan le compte ; si le serveur ne le donne plus, il est gardé et la raison est dite ; de même si
  le serveur répond par une page d'erreur. S'il a gardé sa
  taille, rien ne le voit : supprimer ce fichier, puis relancer la copie. Un manifeste changé est remis
  de même (sans être compté si la relance élargit aussi le choix), sauf un manifeste réécrit d'une copie arrêtée : le supprimer, puis relancer. Une
  `correspondance.txt` abîmée ne se répare pas : la relance fait une nouvelle copie.
- **Dupliquer une copie** : avec `cp -a`, qui garde les dates. Après `cp -r`, ou avec un outil ou un disque
  qui arrondit les dates, une copie finie se complète et se répare aussi, d'après sa table ; seul un segment
  que le serveur n'a plus y est gardé, et compté non vérifié. Une copie arrêtée est refusée si un manifeste
  réécrit doit changer : le supprimer, puis relancer.

**Dossier de destination.** Sont refusés, avec la raison, les chemins que FFmpeg lit mal : « # », « ? »,
« \ », un caractère de contrôle, « & » suivi plus loin d'un « ; », un dossier qui se lirait vide, « . » ou
« .. » sans ses « & » ou une fois décodé (`%2e%2e`), et, pour un MPD, `$Number$` et semblables. Pour un
MPD, un autre « & » ou « $$ » donne un avertissement : FFmpeg peut lire un dossier voisin, s'il existe
(« Tom & Jerry » lu « Tom  Jerry »).

**Copie déplacée ou renommée ensuite.** Éviter un dossier dont le nom contient « # » ou « ? » (pour un MPD,
« &…; » aussi) : FFmpeg pourrait ouvrir un fichier hors de la copie.

**Lire une copie avec un autre lecteur.**

- Les variantes HLS non choisies gardent leur adresse sur le serveur : un autre lecteur peut les y demander.
- Les Representations DASH non choisies ne figurent pas dans le MPD réécrit : la copie se lit sans le
  serveur. Si une Period n'a rien de copié, elle disparaît et les suivantes prennent sa place.
- La copie d'un direct se lit comme un contenu fini : les segments pris au moment de la copie, du premier au
  dernier. La durée est fixée avant le téléchargement : un segment que le serveur a retiré entre-temps, au
  début le plus souvent, reste annoncé et est dit absent. Exception : un MPD dont une durée est inconnue reste en direct, et un lecteur peut en attendre
  la suite.
- FFmpeg ne lit qu'une Period d'un MPD, en ligne comme dans une copie, et s'arrête avec le premier flux fini.
- VLC ne lit pas une Representation à `SegmentBase` dont le segment d'initialisation est un fichier à part.
- Les clés et les licences ne sont pas copiées : leurs adresses restent celles du serveur.

**Autres limites.**

- La réécriture d'un MPD est bornée à 128 Mio de textes et d'adresses, soit environ 460 000 adresses
  écrites une à une ; au-delà, la copie est refusée.
- L'application n'écrit, ne lit et ne supprime rien à travers un lien symbolique ni un montage placés dans
  la copie. Sans `openat2` (noyau avant 5.6, ou appel filtré par un conteneur), elle ne voit pas un
  sous-dossier monté depuis le même système de fichiers : elle peut y lire, y écrire et y supprimer. Elle ne
  voit pas non plus un fichier seul monté, qui peut être lu.
- Un lien dur n'est jamais distingué d'un fichier ordinaire.
- Un fichier de la copie qu'un autre programme échange à l'instant où l'application le remplace est perdu. Sur un
  système de fichiers sans renommage exclusif ni lien dur, un fichier créé à cet instant peut aussi être
  remplacé.
- Compléter une grosse copie sur un disque réseau : « Annuler » peut attendre la fin des accès au disque en
  cours. Beaucoup de copies d'une même adresse dans la destination rallongent le lancement : chacune est
  comparée au serveur.
- Une seule instance écrit une copie à la fois, sauf sur un système de fichiers sans verrou : ne pas y
  lancer deux fois la même copie. Les fichiers partiels d'un arrêt brutal n'y sont pas nettoyés non plus.

## 5. Mode navigateur : `media-analyzer --browser`

Le mode de la 0.6 : le moteur est servi sur `127.0.0.1` et l'interface s'affiche dans le
navigateur par défaut. Chaque lancement est **indépendant** : il démarre son propre moteur sur un
**port libre** choisi par le système, avec un **jeton aléatoire** propre à la session. Rien n'est
partagé entre deux lancements, ni adresse à retenir, ni favori.

Au démarrage, le programme imprime sur la sortie standard l'adresse complète, jeton compris :

```text
URL: http://127.0.0.1:<port>/media-analyzer/?token=<64 caractères hexadécimaux>
```

Garder cette URL secrète : le jeton protège l'application des autres comptes locaux de la
machine (il est exigé par le moteur, pas par les fichiers de l'interface). Les pages d'un autre
site ne peuvent pas utiliser l'application : le serveur contrôle `Host` et `Origin`, refuse les
requêtes d'un autre site (`Sec-Fetch-Site`), exige un en-tête propre à l'interface sur ses
services et interdit l'affichage dans un cadre.

Utiliser `127.0.0.1`, pas `localhost` : `http://localhost:<port>/…` est refusé (protection contre
le rebinding DNS). Le dialogue natif et le glisser-déposer n'existent qu'en fenêtre ; le
navigateur garde la fenêtre « Ouvrir un fichier » intégrée.

- **Options** : `--no-browser` démarre sans ouvrir le navigateur (utiliser l'URL imprimée) ;
  `--static DIR` désigne un autre dossier d'interface.
- **Navigateur** : il reçoit une page de lancement privée
  (`$XDG_RUNTIME_DIR/media-analyzer/open-<pid>.html`, droits 0600, retirée à l'arrêt) qui redirige vers l'URL complète :
  le jeton ne passe jamais sur une ligne de commande, lisible par les autres comptes.
  **Navigateur en snap ou en flatpak** (le Firefox d'Ubuntu est un snap) : il ne peut pas lire
  cette page ; copier l'URL imprimée dans le navigateur.
- **Un 2e onglet prend la main** : l'ancien onglet affiche « Application ouverte dans un autre
  onglet » et un bouton « Reprendre ici ».
- **Arrêter** : menu Fichier, « Quitter l'application » ; l'onglet affiche « Application
  arrêtée ». Depuis un terminal : Ctrl+C. Le programme s'arrête aussi proprement sur SIGTERM et
  SIGHUP (terminal fermé).
- **Jeton absent ou refusé** (onglet resté ouvert sur une instance arrêtée) : relancer
  `media-analyzer --browser` et ouvrir l'URL qu'il imprime.

## 6. Pas de service, de port fixe ni de réglage du mode navigateur

Le mode navigateur n'a aucun réglage : pas de port à choisir (`--port` n'existe pas), pas de
jeton à configurer, pas de fichier `launcher.toml`. Il n'y a plus de service de session : la
fenêtre démarre son propre moteur, sans port, et le mode navigateur se lance à la demande.
`media-analyzer serve` et `media-analyzer url` n'existent plus (usage invalide, code 2).

## 7. Depuis la 0.7.0 : retirer l'ancien service

La 0.7.0 installait une unité utilisateur `media-analyzer.service` (service de session sur le port
fixe 27820, réglé par `launcher.toml`). Les paquets suivants ne la fournissent plus, et leur
installation retire l'activation **globale** qu'une 0.7.0 aurait pu laisser
(`/etc/systemd/user/default.target.wants/`). Une activation faite pour votre compte seul
n'est pas modifiée par un paquet : la retirer une fois, ainsi que les fichiers devenus inutiles.

```bash
systemctl --user disable --now media-analyzer
rm -f ~/.config/media-analyzer/launcher.toml ~/.config/media-analyzer/token
```

Les réglages de l'application (`settings.toml`) restent.

## 8. Mettre à jour

Installer le nouveau paquet comme à la section 2 ou 3 (`apt install` / `dnf install` du nouveau
fichier, celui de sa version d'Ubuntu ou de Fedora). Une fenêtre déjà ouverte continue de
tourner avec l'ancienne version : la fermer, puis relancer. En mode navigateur, une instance déjà lancée sert déjà la nouvelle interface : l'onglet
affiche « L'application a été mise à jour : redémarrez-la pour utiliser la nouvelle version. »
Pour passer à la nouvelle version :

- **mode navigateur** (`media-analyzer --browser`) : « Quitter l'application » (bouton du
  bandeau ou menu Fichier), ou Ctrl+C dans son terminal, puis relancer et ouvrir la nouvelle
  URL imprimée.

## 9. Désinstaller

Venant de la 0.7.0 : retirer d'abord son service (section 7). Puis :

```bash
sudo apt remove media-analyzer      # Ubuntu
sudo dnf remove media-analyzer      # Fedora
```

Les fichiers de votre compte restent ; les supprimer à la main au besoin :

- `~/.config/media-analyzer/` : réglages de l'application (`settings.toml`) et, venant de la
  0.7.0, `launcher.toml` et `token` ;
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
