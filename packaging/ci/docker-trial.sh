#!/usr/bin/env bash
# Essai local du paquet .deb d'une version d'Ubuntu, dans Docker, comme la CI :
#   1. conteneur ubuntu:<version> qui reçoit une copie de HEAD (`git archive` : les
#      modifications non commitées sont ignorées), packaging/ci/deb-build-deps.sh, rustup (stable),
#      Node 24, cargo-deb 3.8.0, puis `cargo xtask package --format deb` ;
#   2. le paquet sort par `docker cp` vers target/package/docker/<version>/ ;
#   3. packaging/ci/verify-deb.sh dans un second conteneur ubuntu:<version> propre ;
#   4. si les paquets 24.04 et 26.04 sont tous deux dans target/package/docker/ : ordre des
#      versions (dpkg --compare-versions) et refus du paquet 24.04 sur une 26.04.
# Rien n'est monté depuis l'hôte : aucun fichier root ni target/ d'une autre glibc dans le dépôt.
# Les conteneurs (ma-trial-<version>-<pid>*) sont supprimés à la sortie, même en échec.
# Usage : packaging/ci/docker-trial.sh <version d'Ubuntu>   (ex. 26.04)
# MA_UBUNTU_MIRROR (facultatif, essai local seulement ; la CI garde le miroir de ses runners) :
# miroir apt des conteneurs, ex. http://fr.archive.ubuntu.com/ubuntu, quand archive.ubuntu.com
# est lent depuis la machine.
set -euo pipefail

if [ $# -ne 1 ] || ! [[ $1 =~ ^[0-9]+\.[0-9]+$ ]]; then
  echo "usage : $0 <version d'Ubuntu> (ex. 26.04)" >&2
  exit 2
fi
version=$1
root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
ci="$root/packaging/ci"
name="ma-trial-$version-$$"
containers=("$name-build" "$name-verify" "$name-cross")
cleanup() {
  docker rm -f "${containers[@]}" >/dev/null 2>&1 || :
}
trap cleanup EXIT
trap 'exit 130' INT TERM
# Miroir apt (MA_UBUNTU_MIRROR) dans le conteneur $1, avant tout appel à apt. Archive et sécurité
# pointent toutes deux vers ce miroir : acceptable pour un essai local (un miroir peut avoir
# quelques heures de retard sur security.ubuntu.com), jamais utilisé par la CI. Format deb822
# (/etc/apt/sources.list.d/ubuntu.sources) et ancien sources.list, s'il en a.
use_mirror() {
  [ -n "${MA_UBUNTU_MIRROR:-}" ] || return 0
  docker exec -e MIRROR="$MA_UBUNTU_MIRROR" "$1" sh -c '
    set -e
    f=/etc/apt/sources.list.d/ubuntu.sources
    if [ -f "$f" ]; then sed -i "s#^URIs:.*#URIs: $MIRROR#" "$f"; fi
    if [ -f /etc/apt/sources.list ]; then
      sed -i -E "s#https?://(archive|security)\.ubuntu\.com/ubuntu/?#$MIRROR#g" /etc/apt/sources.list
    fi
    grep -h -E "^URIs:|^deb " "$f" /etc/apt/sources.list 2>/dev/null | sort -u'
}

# Commande longue (docker exec d'une construction, apt) en arrière-plan puis `wait` : INT ou TERM
# interrompt `wait` aussitôt, et le trap supprime les conteneurs sans attendre la fin de la
# commande. `<&0` garde l'entrée standard (heredoc, tube), qu'un `&` remplacerait par /dev/null.
long() {
  "$@" <&0 &
  wait "$!"
}

out="$root/target/package/docker/$version"
mkdir -p "$out"
rm -f "$out"/*.deb

echo "==> sources : HEAD $(git -C "$root" rev-parse --short HEAD) (modifications non commitées ignorées)"
if [ -n "$(git -C "$root" status --porcelain)" ]; then
  echo "    attention : l'arbre de travail a des modifications, absentes de l'essai"
fi

# 1. Construction
docker run -d --name "$name-build" "ubuntu:$version" sleep infinity >/dev/null
use_mirror "$name-build"
docker exec "$name-build" mkdir -p /src /ci
git -C "$root" archive --format=tar HEAD | docker exec -i "$name-build" tar -x -C /src
docker cp "$ci/deb-build-deps.sh" "$name-build:/ci/"
long docker exec -i "$name-build" bash -s <<'BUILD'
set -euo pipefail
bash /ci/deb-build-deps.sh
# Node 24 : archive officielle, vérifiée par SHASUMS256.txt.
dist=https://nodejs.org/dist/latest-v24.x
tmp=$(mktemp -d)
curl -fsSL "$dist/SHASUMS256.txt" -o "$tmp/SHASUMS256.txt"
tarball=$(grep -o 'node-v24[^ ]*-linux-x64\.tar\.xz' "$tmp/SHASUMS256.txt")
curl -fsSL "$dist/$tarball" -o "$tmp/$tarball"
(cd "$tmp" && grep " $tarball\$" SHASUMS256.txt | sha256sum -c -)
tar -xJf "$tmp/$tarball" -C /usr/local --strip-components=1
node --version
curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
. "$HOME/.cargo/env"
cargo install --locked cargo-deb@3.8.0
cd /src
cargo xtask package --format deb
BUILD

# 2. Sortie du paquet
debs=$(docker exec "$name-build" sh -c 'ls /src/target/package/*.deb')
for deb in $debs; do
  docker cp "$name-build:$deb" "$out/"
done
docker rm -f "$name-build" >/dev/null
deb=$(ls "$out"/*.deb)
echo "==> paquet : $deb"

# 3. Vérification dans un conteneur propre
docker run -d --name "$name-verify" "ubuntu:$version" sleep infinity >/dev/null
use_mirror "$name-verify"
docker exec "$name-verify" mkdir -p /ci /pkg
docker cp "$ci/verify-deb.sh" "$name-verify:/ci/"
docker cp "$deb" "$name-verify:/pkg/"
long docker exec "$name-verify" bash /ci/verify-deb.sh "/pkg/$(basename "$deb")"
docker rm -f "$name-verify" >/dev/null
echo "==> $(basename "$deb") vérifié dans ubuntu:$version"

# 4. Paquets 24.04 et 26.04 ensemble
docker_dir="$root/target/package/docker"
old=$(ls "$docker_dir"/24.04/media-analyzer_*_ubuntu24.04_amd64.deb 2>/dev/null || :)
new=$(ls "$docker_dir"/26.04/media-analyzer_*_ubuntu26.04_amd64.deb 2>/dev/null || :)
if [ -z "$old" ] || [ -z "$new" ]; then
  echo "==> paquets 24.04 et 26.04 pas tous deux présents : contrôles croisés non lancés"
  exit 0
fi
docker run -d --name "$name-cross" ubuntu:26.04 sleep infinity >/dev/null
use_mirror "$name-cross"
docker exec "$name-cross" mkdir -p /pkg
docker cp "$old" "$name-cross:/pkg/"
docker cp "$new" "$name-cross:/pkg/"
# Version Debian lue dans le paquet (le nom livré n'a pas le `~` de la révision).
v_old=$(docker exec "$name-cross" dpkg-deb -f "/pkg/$(basename "$old")" Version)
v_new=$(docker exec "$name-cross" dpkg-deb -f "/pkg/$(basename "$new")" Version)
# 0.6.0-1 : révision des paquets publiés avant les révisions par version d'Ubuntu.
docker exec "$name-cross" dpkg --compare-versions 0.6.0-1 lt "$v_old"
docker exec "$name-cross" dpkg --compare-versions "$v_old" lt "$v_new"
echo "==> ordre : 0.6.0-1 < $v_old < $v_new"
# Index apt, avec nouveaux essais et délais comme dans verify-deb.sh.
apt_opts=(-o Acquire::Retries=3 -o Acquire::http::Timeout=30)
for n in 1 2 3; do
  if long docker exec "$name-cross" apt-get "${apt_opts[@]}" update -qq; then break; fi
  echo "apt-get update : échec (essai $n/3)" >&2
  [ "$n" -lt 3 ] || exit 1
  sleep 20
done
# Refus attendu pour une dépendance non satisfaite (libavcodec60), pas pour une autre raison :
# code 100 d'apt, dépendance non satisfaite et libavcodec60 cités.
status=0
long docker exec -e DEBIAN_FRONTEND=noninteractive "$name-cross" \
  apt-get "${apt_opts[@]}" install -y "/pkg/$(basename "$old")" >"$out/cross-install.log" 2>&1 ||
  status=$?
cat "$out/cross-install.log"
if [ "$status" -eq 0 ]; then
  echo "erreur : le paquet 24.04 s'installe sur ubuntu:26.04 (dépendances non satisfaites attendues)" >&2
  exit 1
fi
if [ "$status" -ne 100 ] ||
  ! grep -q -E 'Unsatisfied dependencies|unmet dependencies' "$out/cross-install.log" ||
  ! grep -q 'libavcodec60' "$out/cross-install.log"; then
  echo "erreur : installation du paquet 24.04 refusée (code $status), mais pas pour la dépendance libavcodec60 non satisfaite (code 100 attendu)" >&2
  exit 1
fi
echo "==> $(basename "$old") refusé par ubuntu:26.04 (dépendances non satisfaites), comme attendu"
