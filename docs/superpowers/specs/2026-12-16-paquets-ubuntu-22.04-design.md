# Paquet Ubuntu 22.04 — conception courte

Date : 2026-12-16. Approche approuvée par le porteur (« fusionne et enchaîne avec 22.04 », après
l'analyse d'ampleur du même jour). Branche `feat/paquets-22.04`, après l'étape 26.04
(`docs/superpowers/specs/2026-12-16-paquets-ubuntu-26.04-design.md`).

## Intention

Le porteur veut un paquet pour Ubuntu 22.04 en plus de 24.04, 26.04 et Fedora 44 (versions
présentes sur les machines à équiper). Il a fixé la règle : si c'était trop gros, on ne le ferait
pas ; l'analyse l'a jugé raisonnable (3 à 4 tâches, aucun changement du code de l'application).

## Constat

Ubuntu 22.04 (jammy) a tout ce qu'il faut (WebKitGTK 4.1 2.50, libsoup 3, glibc 2.35, clang 14),
sauf FFmpeg : 4.4 (`libavcodec58`), sous le minimum de rsmpeg 0.18 (FFmpeg 6 à 8). Le moteur
n'utilise de FFmpeg que libavcodec (décodeurs H.264, HEVC, MPEG-2, VA-API), libavfilter
(`buffer`, `scale_vaapi`, `buffersink`) et libavutil ; ni libavformat ni libswscale.

## Approches

1. **FFmpeg 8 réduit, construit par nous et lié en statique dans le binaire du paquet 22.04**
   (retenue) : rusty_ffmpeg le prévoit (`FFMPEG_PKG_CONFIG_PATH`, `FFMPEG_LINK_MODE=static`) ;
   aucun changement du moteur ; paquet autonome.
2. Dépendre d'un PPA tiers fournissant FFmpeg 6+ : écartée (dépôt tiers à ajouter sur chaque
   machine, fragile).
3. Prendre en charge FFmpeg 4.4 dans `ma-ffmpeg` : écartée (réécriture de ~1 900 lignes, rsmpeg ne
   le permet pas).

## Conception

- **Construction de FFmpeg** : script `packaging/ci/build-ffmpeg.sh <préfixe>` ; source officielle
  d'une version 8.0.x fixée, empreinte SHA-256 vérifiée ; bibliothèques statiques PIC, LGPL (pas
  de `--enable-gpl`), composants réduits à ce que le moteur utilise (décodeurs `h264`, `hevc`,
  `mpeg2video`, leurs parseurs et hwaccels VA-API, filtres `buffer`, `buffersink`, `scale_vaapi`,
  plus ce que rsmpeg exige pour lier ses sept bibliothèques). Même script en CI et dans l'essai
  local.
- **`cargo xtask package`** : inchangé hors 22.04 ; quand `FFMPEG_PKG_CONFIG_PATH` est posée,
  liaison statique et détection de la version de libavcodec par ce chemin (feature `ffmpeg8`).
- **Paquet** : `media-analyzer_<v>_ubuntu22.04_amd64.deb`, version Debian `<v>-1~ubuntu22.04`
  (ordre : 22.04 < 24.04 < 26.04). Dépendances calculées par cargo-deb (VA-API, libdrm,
  WebKitGTK…), sans aucune bibliothèque FFmpeg du système. Le fichier `copyright` mentionne
  FFmpeg (LGPL-2.1-or-later, version, adresse de la source, script de construction).
- **Preuve de décodage** : dans le conteneur 22.04, avec le FFmpeg construit, décoder réellement
  du H.264, du HEVC et du MPEG-2 (tests du moteur sur le corpus généré, ou équivalent) ; le
  binaire livré ne dépend d'aucune `libav*`.
- **CI** : 22.04 ajoutée à la matrice deb/verify-deb (FFmpeg construit dans le job, gardé en cache
  selon l'empreinte du script) ; la publication exige quatre paquets. `verify-deb.sh` accepte,
  pour 22.04, un binaire sans `libavcodec` dans `ldd` (FFmpeg intégré) au lieu de l'exiger.
- **Essai local** : `packaging/ci/docker-trial.sh 22.04` (avec `MA_UBUNTU_MIRROR`), vert de bout en
  bout, plus les contrôles croisés (ordre des versions, paquet 22.04 refusé ou non sur 24.04 :
  constater et documenter le comportement).
- **Docs** : INSTALL.md, BUILD.md, notes 0.7.0, docs/05 (FFmpeg intégré à monter à chaque version
  de l'application : il ne reçoit pas les correctifs de sécurité d'Ubuntu).

## Risques connus

`mold` 1.0 de jammy (repli sur l'éditeur de liens par défaut pour ce paquet si besoin) ; liaison
statique des dépendances de FFmpeg (libva, libdrm) ; libva 2.14 de jammy face aux exigences
VA-API de FFmpeg 8 ; binaire plus gros (~10 Mo).

## Non-buts

arm ; dépôt apt ; mise à jour automatique ; FFmpeg intégré dans les autres paquets.

## Contraintes reprises

PDF jamais commité ; noms et adresses factices ; rien de poussé ni tagué sans accord ; machine
partagée (pas de relance pour la charge) ; corpus générés et publics seulement ;
`contract/v1-names.txt` gelé ; noms de fichiers livrés en `[A-Za-z0-9._-]`.

## Laissé au constructeur

Version exacte de FFmpeg 8.0.x, options de `configure`, mécanisme de cache en CI, méthode de la
preuve de décodage, repli éventuel de l'éditeur de liens.
