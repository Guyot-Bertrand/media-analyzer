#!/usr/bin/env bash
# Installe un paquet .deb de Media Analyzer dans un système Ubuntu propre (conteneur) et le
# vérifie : contrôles de l'étape « Vérifications du paquet installé » du job `verify-deb` de
# .github/workflows/ci.yml, qui appelle ce script (et packaging/ci/docker-trial.sh aussi).
# Usage : verify-deb.sh <paquet.deb>. Root dans un conteneur ; sinon par sudo.
set -euo pipefail

if [ $# -ne 1 ] || [ ! -f "$1" ]; then
  echo "usage : $0 <paquet.deb>" >&2
  exit 2
fi
deb=$(realpath "$1")

sudo=
if [ "$(id -u)" -ne 0 ]; then
  sudo=sudo
fi

# Installation
# Index et installation apt, avec nouveaux essais (3) : un miroir en cours de synchronisation
# fait échouer l'un ou l'autre (« File has unexpected size », 404 sur un paquet remplacé) ; chaque
# essai relit les index. Une connexion bloquée échoue après 30 s et chaque téléchargement est
# retenté 3 fois, au lieu d'attendre sans fin un miroir figé.
apt_install() {
  local n opts=(-o Acquire::Retries=3 -o Acquire::http::Timeout=30)
  for n in 1 2 3; do
    if $sudo apt-get "${opts[@]}" update &&
      $sudo env DEBIAN_FRONTEND=noninteractive apt-get "${opts[@]}" install -y "$@"; then
      return 0
    fi
    echo "apt-get update/install : échec (essai $n/3)" >&2
    [ "$n" -eq 3 ] || sleep 20
  done
  return 1
}
apt_install "$deb" desktop-file-utils systemd curl

# Fichiers de travail (ldd.txt, index.html, asset.headers) hors du dossier courant.
cd "$(mktemp -d)"

# Vérifications du paquet installé
# Bibliothèques du binaire (FFmpeg du système, sauf pour 22.04 qui l'intègre ; VA-API,
# WebKitGTK 4.1, GTK 3) toutes résolues par les dépendances du paquet.
ldd /usr/bin/media-analyzer > ldd.txt
if grep -q 'not found' ldd.txt; then
  grep 'not found' ldd.txt
  echo "::error::bibliothèques introuvables pour /usr/bin/media-analyzer (voir ci-dessus)"
  exit 1
fi
if ! grep libwebkit2gtk-4.1 ldd.txt; then
  echo "::error::libwebkit2gtk-4.1 absente de ldd /usr/bin/media-analyzer"
  exit 1
fi
# Variante attendue lue dans le paquet, pas dans ldd : le paquet Ubuntu 22.04 (révision
# ~ubuntu22.04) intègre FFmpeg (packaging/ci/build-ffmpeg.sh), les autres lient celui du système.
# Vrai quel que soit le système où le paquet est vérifié (22.04 sur 24.04 compris).
ffmpeg_libs='lib(av(codec|format|util|filter|device)|sw(scale|resample)|postproc)\.so'
version=$(dpkg-deb -f "$deb" Version)
if [[ $version == *~ubuntu22.04 ]]; then
  # Aucune bibliothèque FFmpeg du système, pas même une seule (liaison à moitié statique), et
  # les décodeurs de FFmpeg dans le binaire : nom long du décodeur H.264, qui n'est dans le
  # binaire que s'il est lié en statique.
  if grep -E "$ffmpeg_libs" ldd.txt; then
    echo "::error::paquet $version (FFmpeg intégré) : bibliothèques FFmpeg du système liées (voir ci-dessus)"
    exit 1
  fi
  marker='H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10'
  if ! grep -a -q -F "$marker" /usr/bin/media-analyzer; then
    echo "::error::paquet $version : FFmpeg intégré absent de /usr/bin/media-analyzer (« $marker » absent)"
    exit 1
  fi
  echo "FFmpeg intégré (paquet $version : aucune bibliothèque FFmpeg liée, décodeur H.264 dans le binaire)"
else
  if ! grep -E 'libavcodec\.so' ldd.txt; then
    echo "::error::paquet $version : libavcodec absente de ldd /usr/bin/media-analyzer"
    exit 1
  fi
  echo "FFmpeg du système (paquet $version : libavcodec liée)"
fi
media-analyzer --version
# Autorités du système pour les URL HTTPS (rustls les lit au démarrage du client HTTP) : la
# dépendance du paquet est la seule garde. Le magasin vérifié ensuite peut aussi venir d'un autre
# paquet de l'image (curl recommande ca-certificates) : ce contrôle ne dit que son état final.
if ! dpkg-deb -f "$deb" Depends | grep -q -w ca-certificates; then
  echo "::error::ca-certificates absent des dépendances du paquet"
  exit 1
fi
if [ ! -s /etc/ssl/certs/ca-certificates.crt ]; then
  echo "::error::/etc/ssl/certs/ca-certificates.crt absent ou vide après l'installation"
  exit 1
fi
# Aucun crochet de test dans le binaire livré (feature test-hooks) : mêmes marqueurs que
# `TEST_HOOK_MARKERS` de xtask/src/package.rs, déjà vérifiés par `cargo xtask package`.
hooks='MA_TEST_(DIALOG|LOG|HOLD_INDEX)|test_drop|test_frame_stats'
if grep -a -q -E "$hooks" /usr/bin/media-analyzer; then
  grep -a -o -E "$hooks" /usr/bin/media-analyzer | sort -u
  echo "::error::crochets de test dans /usr/bin/media-analyzer (voir ci-dessus)"
  exit 1
fi
desktop-file-validate /usr/share/applications/media-analyzer.desktop
# Plus de service de session : aucun fichier systemd dans le paquet.
if dpkg -L media-analyzer | grep -i systemd; then
  echo "::error::fichier systemd dans le paquet (voir ci-dessus)"
  exit 1
fi
# Installation par-dessus une 0.7.0 : le lien d'activation globale qu'elle a pu laisser
# (dangereux : il pointe vers une unité retirée) est supprimé par le postinst.
wants=/etc/systemd/user/default.target.wants
$sudo mkdir -p "$wants"
$sudo ln -sf /usr/lib/systemd/user/media-analyzer.service "$wants/media-analyzer.service"
apt_install --reinstall "$deb"
if [ -e "$wants/media-analyzer.service" ] || [ -L "$wants/media-analyzer.service" ]; then
  echo "::error::$wants/media-analyzer.service resté après l'installation"
  exit 1
fi
echo "ancienne activation du service retirée à l'installation"
# Essai : `--browser --no-browser`, port libre et jeton de session lus sur la ligne « URL: » ;
# arrêt par SIGTERM, code 0.
# Dans un conteneur de job, GitHub fixe HOME=/github/home, monté depuis l'hôte et
# appartenant à un autre compte que root : le moteur refuse à raison ce dossier de
# travail (ancêtre non sûr). On lance donc avec le HOME réel du compte (/root en conteneur).
: >out.txt
HOME="$(getent passwd "$(id -u)" | cut -d: -f6)" media-analyzer --browser --no-browser >out.txt &
pid=$!
# Arrêt sur un échec : SIGTERM seulement si le processus tourne encore, sinon son code.
stop_app() {
  if kill -0 "$pid" 2>/dev/null; then
    kill -TERM "$pid" 2>/dev/null || :
  else
    status=0
    wait "$pid" || status=$?
    echo "media-analyzer --browser déjà arrêté (code $status)"
  fi
}
up=
url=
for _ in $(seq 30); do
  url=$(sed -n 's/^URL: //p' out.txt | head -n 1)
  if [ -n "$url" ]; then up=1; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then
    status=0
    wait "$pid" || status=$?
    echo "::error::media-analyzer --browser s'est arrêté avant d'imprimer son URL (code $status)"
    exit 1
  fi
  sleep 0.5
done
if [ -z "$up" ]; then
  echo "::error::aucune ligne « URL: » après 30 essais"
  stop_app
  exit 1
fi
# `url` : http://127.0.0.1:<port>/media-analyzer/?token=<jeton> ; base sans jeton.
base=${url%%\?token=*}
token=${url##*\?token=}
if [ "$base" = "$url" ] || ! [[ $token =~ ^[0-9a-f]{64}$ ]] || [[ $base == *:27820/* ]]; then
  echo "::error::URL inattendue (jeton de session de 64 hexadécimaux, port libre attendus)"
  stop_app
  exit 1
fi
code=$(curl -sS --max-time 2 -o index.html -w '%{http_code}' "$base") || :
if [ "$code" != 200 ] || ! grep -q '<title>Media Analyzer</title>' index.html; then
  echo "::error::$base : code $code, ou page d'accueil inattendue"
  stop_app
  exit 1
fi
# Un fichier assets/index-*.js cité par la page : 200, gardé un an (immutable).
asset=$(grep -o 'assets/index-[^"]*\.js' index.html | head -n 1)
code=
if [ -n "$asset" ]; then
  code=$(curl -sS --max-time 2 -o /dev/null -D asset.headers -w '%{http_code}' "$base$asset") || :
fi
if [ "$code" != 200 ] || ! grep -qi '^cache-control:.*immutable' asset.headers; then
  echo "::error::$base$asset : code $code, ou sans Cache-Control immutable"
  stop_app
  exit 1
fi
# Routes du pont : 401 sans le jeton, 200 avec.
info="${base}host/info"
without=$(curl -sS --max-time 2 -o /dev/null -w '%{http_code}' -H 'x-ma-client: 1' "$info") || :
with=$(curl -sS --max-time 2 -o /dev/null -w '%{http_code}' -H 'x-ma-client: 1' -H "x-ma-token: $token" "$info") || :
if [ "$without" != 401 ] || [ "$with" != 200 ]; then
  echo "::error::$info : $without sans jeton (401 attendu), $with avec (200 attendu)"
  stop_app
  exit 1
fi
# Le processus peut être sorti entre le dernier essai et ici : dit, pas un échec muet de
# `kill` sous `bash -e`.
if ! kill -0 "$pid" 2>/dev/null; then
  status=0
  wait "$pid" || status=$?
  echo "::error::media-analyzer --browser s'est arrêté avant SIGTERM (code $status)"
  exit 1
fi
kill -TERM "$pid" 2>/dev/null || :
# Attente bornée (10 s) de la sortie après SIGTERM.
for _ in $(seq 20); do
  kill -0 "$pid" 2>/dev/null || break
  sleep 0.5
done
if kill -0 "$pid" 2>/dev/null; then
  echo "::error::media-analyzer --browser tourne encore 10 s après SIGTERM"
  kill -KILL "$pid" 2>/dev/null || :
  exit 1
fi
status=0
wait "$pid" || status=$?
if [ "$status" -ne 0 ]; then
  echo "::error::media-analyzer --browser est sorti en $status après SIGTERM (0 attendu)"
  exit 1
fi
echo "--browser : $base → 200, routes du pont 401 sans jeton / 200 avec, sortie en 0 après SIGTERM"
