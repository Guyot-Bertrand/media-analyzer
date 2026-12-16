# Paquet Ubuntu 26.04 et retrait d'arm — conception courte

Date : 2026-12-16. Approuvée par le porteur (« ok »). Branche `feat/paquets-26.04`.

## Intention

Avant de clore M6, le porteur repasse sur le packaging : il lui faut des paquets pour Ubuntu
22.04 et 26.04 en plus de l'existant (Ubuntu 24.04 `.deb`, Fedora 44 `.rpm`) ; arm n'a pas
d'intérêt aujourd'hui. Il choisit de commencer par 26.04, le moins risqué ; 22.04 vient ensuite
(étape séparée).

## Constats

- Ubuntu 26.04 (resolute) : FFmpeg 8.0.1 (`libavcodec62`, feature `ma-ffmpeg/ffmpeg8` déjà
  prévue), `libwebkit2gtk-4.1-0` 2.52, glibc 2.43.
- Ubuntu 22.04 (jammy) : FFmpeg 4.4 (`libavcodec58`), en dessous de ce que rsmpeg 0.18 sait lier
  (FFmpeg 6 à 8) — hors de cette étape.
- arm n'est construit ni publié par la CI ; seuls `xtask/src/package.rs` (aarch64 accepté),
  `deny.toml` (graphe x86_64 et aarch64) et BUILD.md le mentionnent.

## Approches

1. **Construction dans un conteneur `ubuntu:26.04`** (retenue) : même schéma que le `.rpm`
   construit dans `fedora:44` ; le paquet est lié aux bibliothèques de 26.04.
2. Construction sur 24.04 et paquet déclaré compatible 26.04 : écartée, le binaire serait lié à
   `libavcodec60`, absente de 26.04.
3. Paquet universel (FFmpeg embarqué) : écartée pour 26.04, sans objet tant que le FFmpeg du
   système convient ; à reconsidérer pour 22.04.

## Conception

- **CI (`.github/workflows/ci.yml`)** : job `deb-26.04` construit dans `container: ubuntu:26.04`
  (mêmes dépendances que BUILD.md, `cargo xtask package --format deb`), et job de vérification
  dans un `ubuntu:26.04` propre, mêmes contrôles que la vérification 24.04 (y compris l'absence
  de crochets de test). La publication rassemble les trois paquets et `SHA256SUMS`.
- **libclang** : si bindgen (rsmpeg 0.18) génère des structures vides avec le clang par défaut de
  26.04, comme sur Fedora 44 avec libclang 22, on épingle une libclang qui marche et on le
  commente comme pour Fedora.
- **Nom et version des `.deb`** (choix du contrôleur) : révision `1~ubuntu<VERSION_ID>`, soit
  `media-analyzer_0.7.0-1~ubuntu24.04_amd64.deb` et `media-analyzer_0.7.0-1~ubuntu26.04_amd64.deb`.
  Le paquet 26.04 l'emporte sur le 24.04 lors d'une mise à niveau d'Ubuntu ; les deux sont
  au-dessus de la 0.6.0 publiée (`0.6.0-1`). Hors Ubuntu (Debian, dérivées sans `ID=ubuntu`),
  révision `1` comme aujourd'hui (paquet d'essai).

  > **Amendement (2026-12-16, ruling du contrôleur, tâche 3)** : les fichiers livrés s'appellent
  > `media-analyzer_<v>_ubuntu<V>_amd64.deb` (`media-analyzer_0.7.0_ubuntu24.04_amd64.deb`,
  > `media-analyzer_0.7.0_ubuntu26.04_amd64.deb`), car GitHub renomme les caractères spéciaux
  > (dont `~`) des fichiers joints à une version. La version Debian est inchangée :
  > `<v>-1~ubuntu<V>`, ce qui garde l'ordre des versions ci-dessus.
- **Retrait d'arm** : `package_arch` refuse toute architecture autre que x86_64 ; `deny.toml`
  `targets = ["x86_64-unknown-linux-gnu"]` ; BUILD.md, INSTALL.md (26.04 ajoutée, paquet à
  choisir selon la version d'Ubuntu) et `docs/versions/0.7.0.md` à jour.
- **Essai local d'abord** : construction et installation du paquet dans un conteneur Docker
  `ubuntu:26.04` avant de toucher la CI (pas de sudo ; machine partagée, garde de charge du plan
  seulement).

## Non-buts

Ubuntu 22.04 (étape suivante) ; arm ; dépôt apt signé ; AppImage, Flatpak, Snap.

## Contraintes reprises

PDF jamais commité ; métadonnées publiées avec noms et adresses factices ; rien de fusionné,
poussé ni tagué sans accord du porteur ; corpus générés et publics seulement ;
`contract/v1-names.txt` gelé.

## Laissé au constructeur

Ordre exact des jobs CI, factorisation éventuelle des étapes de vérification 24.04/26.04,
version de libclang si l'épinglage est nécessaire.
