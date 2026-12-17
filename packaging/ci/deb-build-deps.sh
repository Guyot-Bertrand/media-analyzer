#!/usr/bin/env bash
# Dépendances de construction du paquet .deb sur Ubuntu (BUILD.md §1), plus git et
# ca-certificates (absents d'une image ubuntu:<version> nue). Partagé par le job `deb` de
# .github/workflows/ci.yml et par packaging/ci/docker-trial.sh.
# Root dans un conteneur ; sinon par sudo (runner GitHub).
set -euo pipefail

sudo=
if [ "$(id -u)" -ne 0 ]; then
  sudo=sudo
fi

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
# FFmpeg : celui du système, sauf sur Ubuntu 22.04 (FFmpeg 4.4, trop ancien pour rsmpeg 0.18) ;
# FFmpeg y est construit par packaging/ci/build-ffmpeg.sh, avec ses dépendances de construction.
# shellcheck source=/dev/null
. /etc/os-release
if [ "${ID:-}" = ubuntu ] && [ "${VERSION_ID:-}" = 22.04 ]; then
  ffmpeg=(nasm xz-utils libdrm-dev libva-dev)
else
  ffmpeg=(
    libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libavfilter-dev libavdevice-dev
    libswresample-dev libva-dev
  )
fi
apt_install \
  build-essential curl wget file pkg-config clang libclang-dev mold git ca-certificates \
  libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev \
  "${ffmpeg[@]}"
