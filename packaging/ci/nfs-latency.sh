#!/usr/bin/env bash
# Partage NFS à latence simulée pour la mesure PERF.NET.01 (`cargo xtask measure`, M7 Tâche 14).
#
#   nfs-latency.sh up   ÉTAT CORPUS   serveur, latence, montage ; écrit ÉTAT/share.env
#   nfs-latency.sh down ÉTAT          démontage, arrêt du conteneur, dossier ÉTAT retiré
#
# up :
#   1. dossier exporté ÉTAT/export : liens physiques de uhd_big.ts et ts_ref.ts du corpus (aucune
#      copie de 4 Go ; même système de fichiers exigé), copie de ts_cbr25.ts en trunc.ts (tronquée
#      côté serveur par le banc) ;
#   2. serveur NFSv4 dans un conteneur Docker local (image publique MA_NFS_IMAGE, défaut
#      itsthenetwork/nfs-server-alpine:12, déjà employée par tools/nfs-bench), --privileged : il sert
#      avec le noyau de l'hôte (module nfsd) ; réseau Docker dédié ;
#   3. latence posée DANS le conteneur : tc qdisc … netem delay 5ms sur son interface (sortie du
#      serveur, donc 5 ms par aller-retour) ;
#   4. montage en lecture seule sur ÉTAT/mnt (dossier temporaire), sans sudo : `mount` d'un
#      utilisateur ordinaire ne réussit qu'avec une ligne `user` de /etc/fstab ;
#   5. attente de la fin de la période de grâce NFSv4 (ouverture de ts_ref.ts, au plus 150 s).
# Une commande privilégiée nécessaire (module noyau absent, montage refusé) : le script ne demande
# jamais de mot de passe et ne lance jamais sudo ; il imprime les commandes à lancer par le porteur,
# défait ce qu'il a fait et sort avec le code 3 (la mesure note alors PERF.NET.01 manquante).
# Tout autre échec : code 1, après le même nettoyage.
#
# down : démonte ÉTAT/mnt s'il est monté (sans sudo ; s'il faut sudo, la commande est imprimée et
# le code est 1), retire la règle de latence avec le conteneur et le réseau, puis ÉTAT (jamais un
# dossier encore monté). Sans effet sur ce qui n'existe pas : il peut toujours être appelé.

set -euo pipefail

CONTAINER=ma-measure-nfs
NETWORK=ma-measure-nfs-net
IMAGE="${MA_NFS_IMAGE:-itsthenetwork/nfs-server-alpine:12}"
DELAY_MS=5
PRIVILEGE=3

usage() {
    echo "usage : $0 up ÉTAT CORPUS | $0 down ÉTAT" >&2
    exit 2
}

if [[ $EUID -eq 0 ]]; then
    echo "à lancer en utilisateur normal, jamais sous sudo" >&2
    exit 2
fi

# Commande bornée (aucune attente sans fin).
bounded() {
    timeout --kill-after=10 "$@"
}

mounted() {
    awk -v m="$1" '$2 == m { found = 1 } END { exit !found }' /proc/mounts
}

down() {
    local state="$1" mnt="$1/mnt" code=0
    if mounted "$mnt"; then
        if ! bounded 60 umount "$mnt" 2>/dev/null; then
            echo "démontage refusé sans droits : à lancer par le porteur :" >&2
            echo "    sudo umount $mnt" >&2
            code=1
        fi
    fi
    bounded 60 docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
    bounded 60 docker network rm "$NETWORK" >/dev/null 2>&1 || true
    if [[ -d $state ]] && ! mounted "$mnt"; then
        rm -rf -- "$state"
    fi
    return "$code"
}

# Sortie de `up` en échec : tout est défait, `code` rendu.
fail() {
    local code="$1"
    shift
    echo "$*" >&2
    down "$STATE" || true
    exit "$code"
}

up() {
    STATE="$1"
    local corpus="$2" export_dir="$1/export" mnt="$1/mnt"
    [[ -f $corpus/uhd_big.ts && -f $corpus/ts_ref.ts && -f $corpus/ts_cbr25.ts ]] ||
        { echo "corpus incomplet dans $corpus (cargo xtask corpus gen --big)" >&2; exit 1; }
    command -v docker >/dev/null || { echo "docker absent" >&2; exit 1; }
    command -v mount.nfs4 >/dev/null || [[ -x /sbin/mount.nfs4 || -x /usr/sbin/mount.nfs4 ]] ||
        { echo "mount.nfs4 absent : installer nfs-common" >&2; exit 1; }
    bounded 30 docker info >/dev/null 2>&1 ||
        { echo "docker inutilisable par cet utilisateur (groupe docker ?)" >&2; exit 1; }
    # Le serveur du conteneur est celui du noyau de l'hôte : module nfsd, chargé par root seul.
    if ! grep -qw nfsd /proc/filesystems; then
        echo "module noyau nfsd absent : à lancer par le porteur, puis relancer la mesure :" >&2
        echo "    sudo modprobe nfsd" >&2
        echo "    sudo modprobe sch_netem   # latence (tc netem), si le module n'est pas chargé" >&2
        echo "le montage demandera ensuite les droits (voir le message de l'étape de montage)" >&2
        exit "$PRIVILEGE"
    fi
    if [[ -e $STATE ]]; then
        echo "$STATE existe déjà (mesure précédente interrompue ?) : $0 down $STATE" >&2
        exit 1
    fi
    trap 'fail 1 "partage NFS : interrompu"' INT TERM
    mkdir -p "$export_dir" "$mnt"
    ln "$corpus/uhd_big.ts" "$export_dir/uhd_big.ts" ||
        fail 1 "lien physique de uhd_big.ts impossible : ÉTAT ($STATE) doit être sur le système de fichiers du corpus"
    ln "$corpus/ts_ref.ts" "$export_dir/ts_ref.ts" || fail 1 "lien physique de ts_ref.ts impossible"
    cp "$corpus/ts_cbr25.ts" "$export_dir/trunc.ts"
    bounded 60 docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
    bounded 60 docker network rm "$NETWORK" >/dev/null 2>&1 || true
    bounded 60 docker network create "$NETWORK" >/dev/null || fail 1 "réseau Docker non créé"
    bounded 120 docker run -d --name "$CONTAINER" --privileged --network "$NETWORK" \
        -v "$export_dir:/export:ro" -e SHARED_DIRECTORY=/export "$IMAGE" >/dev/null ||
        fail 1 "conteneur $IMAGE non lancé"
    local ip
    ip="$(bounded 30 docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$CONTAINER")"
    [[ -n $ip ]] || fail 1 "adresse du conteneur introuvable"
    if ! bounded 30 docker exec "$CONTAINER" tc qdisc add dev eth0 root netem delay "${DELAY_MS}ms"; then
        fail "$PRIVILEGE" "latence non posée (module sch_netem ?) : à lancer par le porteur : sudo modprobe sch_netem"
    fi
    echo "serveur NFS : $ip ($CONTAINER), latence ${DELAY_MS} ms ; montage sur $mnt"
    local ok=0
    local out
    for _ in $(seq 1 30); do
        if out="$(bounded 30 mount -t nfs4 -o "vers=4.2,proto=tcp,port=2049,ro" "$ip:/" "$mnt" 2>&1)"; then
            ok=1
            break
        fi
        # Refus pour droits (« only root ») : inutile d'insister. Sinon, serveur pas encore prêt.
        if grep -qiE "root|permission|privilege" <<<"$out"; then
            break
        fi
        sleep 1
    done
    if [[ $ok -eq 0 ]]; then
        fail "$PRIVILEGE" "montage NFS refusé sans droits. Le porteur peut, pendant que le conteneur tourne :
    sudo mount -t nfs4 -o vers=4.2,proto=tcp,port=2049,ro $ip:/ $mnt
  (puis sudo umount $mnt à la fin), ou autoriser ce montage à l'utilisateur par une ligne de /etc/fstab :
    $ip:/ $mnt nfs4 vers=4.2,proto=tcp,port=2049,ro,user,noauto 0 0"
    fi
    echo "attente de la fin de la période de grâce NFSv4 (au plus 150 s)"
    bounded 150 sh -c ': < "$1"' sh "$mnt/ts_ref.ts" || fail 1 "période de grâce NFSv4 non levée en 150 s"
    printf 'MOUNT=%s\nSERVER=%s\n' "$mnt" "$export_dir" >"$STATE/share.env"
    trap - INT TERM
    echo "partage NFS prêt : $mnt (lecture seule), exporté depuis $export_dir"
}

case "${1:-}" in
    up) [[ $# -eq 3 ]] || usage; up "$2" "$3" ;;
    down) [[ $# -eq 2 ]] || usage; down "$2" ;;
    *) usage ;;
esac
