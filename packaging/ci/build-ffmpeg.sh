#!/usr/bin/env bash
# FFmpeg 8 réduit, en bibliothèques statiques PIC, pour le paquet Ubuntu 22.04 (dont le FFmpeg 4.4
# est trop ancien pour rsmpeg 0.18) : décodeurs H.264, HEVC et MPEG-2 avec leurs parseurs et leurs
# hwaccels VA-API, filtre scale_vaapi (buffer et buffersink, toujours construits, ne se
# sélectionnent pas) ; les sept bibliothèques que lie rusty_ffmpeg (avcodec, avdevice, avfilter,
# avformat, avutil, swresample, swscale) sont toutes produites, même presque vides. LGPL : ni
# --enable-gpl ni --enable-nonfree.
#
# Usage : build-ffmpeg.sh <préfixe>   (ex. /opt/ffmpeg ; hors de /usr)
# Résultat : <préfixe>/lib/*.a, <préfixe>/lib/pkgconfig/*.pc, <préfixe>/include/. Puis :
#   FFMPEG_PKG_CONFIG_PATH=<préfixe>/lib/pkgconfig cargo xtask package
# (cargo xtask y lit la version de libavcodec et lie FFmpeg en statique, BUILD.md).
#
# Idempotent : ne refait rien si <préfixe> contient déjà la même construction (même version, même
# empreinte, mêmes options : fichier <préfixe>/share/ffmpeg-build-stamp). Le préfixe doit être
# absent, vide ou issu de ce script ; il est alors vidé avant l'installation.
# Dépendances de construction (installées par packaging/ci/deb-build-deps.sh) : compilateur C
# (gcc, que configure appelle par défaut), make, nasm, pkg-config, curl, xz, libva-dev (libva,
# libva-drm) et libdrm-dev. Il en manque une : échec, avec son nom.
set -euo pipefail

version=8.0.4
sha256=4ac09a40b68b0d5328c195b264ed92021d821bfc26dfba80c3be25c47aec2e3a
url="https://ffmpeg.org/releases/ffmpeg-$version.tar.xz"

if [ $# -ne 1 ] || [ -z "$1" ]; then
  echo "usage : $0 <préfixe>" >&2
  exit 2
fi
case $1 in
  /*) prefix=${1%/} ;;
  *) prefix=$PWD/${1%/} ;;
esac
if [ -z "$prefix" ]; then
  echo "erreur : préfixe / refusé : choisir un préfixe dédié (ex. /opt/ffmpeg)" >&2
  exit 2
fi

# Listes de composants séparées par des virgules : syntaxe de configure, pas des éléments.
# shellcheck disable=SC2054
options=(
  --disable-everything --disable-programs --disable-doc --disable-network
  --disable-autodetect --enable-pthreads # pthreads est autodétecté : sans lui, pas de threads
  --enable-static --disable-shared --enable-pic --disable-debug
  --enable-vaapi --enable-libdrm
  --enable-decoder=h264,hevc,mpeg2video
  --enable-parser=h264,hevc,mpegvideo
  --enable-hwaccel=h264_vaapi,hevc_vaapi,mpeg2_vaapi
  --enable-filter=scale_vaapi
)
stamp_file="$prefix/share/ffmpeg-build-stamp"
stamp="ffmpeg $version sha256 $sha256 options ${options[*]}"

if [ -f "$stamp_file" ] && [ "$(cat "$stamp_file")" = "$stamp" ]; then
  echo "==> FFmpeg $version déjà construit dans $prefix"
  exit 0
fi
if [ -e "$prefix" ] && [ ! -d "$prefix" ]; then
  echo "erreur : $prefix existe et n'est pas un dossier : choisir un préfixe dédié" >&2
  exit 1
fi
if [ -d "$prefix" ] && [ ! -f "$stamp_file" ] && [ -n "$(ls -A "$prefix")" ]; then
  echo "erreur : $prefix n'est pas vide et ne vient pas de $0 : choisir un préfixe dédié" >&2
  exit 1
fi

missing=()
for tool in gcc make nasm pkg-config curl xz sha256sum; do
  command -v "$tool" >/dev/null || missing+=("$tool")
done
if command -v pkg-config >/dev/null; then
  for pc in libva libva-drm libdrm; do
    pkg-config --exists "$pc" || missing+=("$pc (pkg-config)")
  done
fi
if [ ${#missing[@]} -gt 0 ]; then
  echo "erreur : dépendances de construction absentes : ${missing[*]}" >&2
  echo "         (packaging/ci/deb-build-deps.sh les installe)" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

echo "==> FFmpeg $version : $url"
curl -fsSL --retry 3 -o "$work/ffmpeg.tar.xz" "$url"
echo "$sha256  $work/ffmpeg.tar.xz" | sha256sum -c -
tar -xJf "$work/ffmpeg.tar.xz" -C "$work"

src="$work/ffmpeg-$version"
(
  cd "$src"
  ./configure --prefix="$prefix" "${options[@]}" || {
    tail -n 40 ffbuild/config.log >&2
    exit 1
  }
  make -j"$(nproc)"
)
rm -rf "$prefix"
make -C "$src" install
mkdir -p "$prefix/share"
echo "$stamp" >"$stamp_file"
echo "==> FFmpeg $version installé dans $prefix (libavcodec $(
  PKG_CONFIG_PATH="$prefix/lib/pkgconfig" pkg-config --modversion libavcodec
))"
