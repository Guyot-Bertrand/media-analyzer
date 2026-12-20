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
#      itsthenetwork/nfs-server-alpine:12 épinglée par son empreinte, déjà employée par
#      tools/nfs-bench), --privileged : il sert avec le noyau de l'hôte (module nfsd) ; réseau
#      Docker dédié, de sous-réseau SUBNET et d'adresse fixe SERVER_IP (hors des plages automatiques
#      de Docker et du réseau local) ; conteneur et réseau portent l'étiquette LABEL, seuls retirés
#      par ce script ;
#   3. latence posée DANS le conteneur : tc qdisc … netem delay 5ms sur son interface (sortie du
#      serveur, donc 5 ms par aller-retour) ;
#   4. montage en lecture seule, `soft` (une lecture sans réponse échoue au bout de quelques
#      secondes au lieu de bloquer l'application), sur ÉTAT/mnt, sans sudo : `mount ÉTAT/mnt` lit
#      source, type et options dans une ligne `user,noauto` de /etc/fstab, que le porteur ajoute une
#      fois (`cargo xtask measure --nfs-fstab-line` l'imprime ; le script l'imprime aussi quand elle
#      manque). ÉTAT est donc fixe : target/measure-nfs du dépôt ;
#   5. attente de la fin de la période de grâce NFSv4 (ouverture de ts_ref.ts, au plus 150 s).
# Une commande privilégiée nécessaire (module noyau absent, ligne fstab absente, montage refusé) :
# le script ne demande jamais de mot de passe et ne lance jamais sudo ; il imprime ce que le
# porteur doit faire, défait ce qu'il a fait et sort avec le code 3 (la mesure note alors
# PERF.NET.01 manquante). Tout autre échec (dont un sous-réseau déjà pris par un autre réseau
# Docker) : code 1, après le même nettoyage (piège EXIT : toute sortie en échec, même anticipée par
# `set -e` ou un signal, défait ce qui a été fait).
# Un seul état à la fois : `up` refuse un ÉTAT tenu par un processus vivant (fichier ÉTAT/owner.pid,
# le processus qui a lancé `up`) ; l'état d'une mesure tuée (processus disparu) est démonté (sans
# sudo ; sinon la commande est imprimée) et retiré.
#
# down : démonte ÉTAT/mnt s'il est monté (sans sudo ; s'il faut sudo, la commande est imprimée et
# le code est 1), retire la règle de latence avec le conteneur et le réseau, puis ÉTAT (jamais un
# dossier encore monté). Sans effet sur ce qui n'existe pas : il peut toujours être appelé.

set -euo pipefail

CONTAINER=ma-measure-nfs
NETWORK=ma-measure-nfs-net
# Sous-réseau et adresse fixes, hors des plages automatiques de Docker et du réseau local ; repris
# tels quels par la ligne fstab (xtask : NFS_SERVER_IP).
SUBNET=10.250.250.0/29
SERVER_IP=10.250.250.2
# Tag 12, empreinte relevée le 2026-12-19.
IMAGE="${MA_NFS_IMAGE:-itsthenetwork/nfs-server-alpine@sha256:7fa99ae65c23c5af87dd4300e543a86b119ed15ba61422444207efc7abd0ba20}"
LABEL=org.media-analyzer.measure-nfs
MOUNT_OPTS="vers=4.2,proto=tcp,port=2049,ro,soft,timeo=50,retrans=2"
DELAY_MS=5
PRIVILEGE=3
# État tenu par une autre mesure vivante : rien n'est fait, rien n'est défait (xtask : NFS_STATE_HELD).
HELD=4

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

# Conteneur et réseau de ce script (étiquette LABEL) : jamais un autre du même nom.
remove_ours() {
    local id
    id="$(bounded 30 docker ps -aq --filter "label=$LABEL" --filter "name=^${CONTAINER}\$")" || true
    [[ -z $id ]] || bounded 60 docker rm -f "$id" >/dev/null 2>&1 || true
    id="$(bounded 30 docker network ls -q --filter "label=$LABEL" --filter "name=^${NETWORK}\$")" || true
    [[ -z $id ]] || bounded 60 docker network rm "$id" >/dev/null 2>&1 || true
}

# Ligne de /etc/fstab qui autorise le montage de `$1` par l'utilisateur.
fstab_line() {
    echo "$SERVER_IP:/ $1 nfs4 $MOUNT_OPTS,user,noauto 0 0"
}

# Point de montage `$1` autorisé par /etc/fstab avec la source attendue (`mount "$1"` en dépend).
fstab_has() {
    awk -v m="$1" -v s="$SERVER_IP:/" '$1 == s && $2 == m && $3 == "nfs4" { found = 1 } END { exit !found }' \
        /etc/fstab 2>/dev/null
}

# État existant `$1` : tenu par un processus vivant (refus), ou laissé par une mesure tuée (démonté
# et retiré, avec le conteneur et le réseau qui restent).
sweep() {
    local state="$1" pid=""
    if [[ -e $state ]]; then
        [[ ! -f $state/owner.pid ]] || pid="$(<"$state/owner.pid")"
        if [[ $pid =~ ^[0-9]+$ ]] && kill -0 "$pid" 2>/dev/null; then
            echo "$state est tenu par le processus $pid (une mesure en cours ?) : un seul état à la fois" >&2
            exit "$HELD"
        fi
        if mounted "$state/mnt" && ! bounded 60 umount -l "$state/mnt" 2>/dev/null; then
            echo "montage laissé par une mesure interrompue : à démonter par le porteur :" >&2
            echo "    sudo umount -l $state/mnt" >&2
            exit 1
        fi
        echo "état d'une mesure interrompue retiré : $state"
        rm -rf -- "$state"
    fi
    remove_ours
}

down() {
    local state mnt code=0
    state="$(realpath -m -- "$1")"
    mnt="$state/mnt"
    # Un état tenu par un autre processus vivant que l'appelant n'est pas à défaire.
    if [[ -f $state/owner.pid ]]; then
        local owner
        owner="$(<"$state/owner.pid")"
        if [[ $owner =~ ^[0-9]+$ && $owner != "$PPID" ]] && kill -0 "$owner" 2>/dev/null; then
            echo "$state est tenu par le processus $owner : rien n'est démonté ni retiré" >&2
            return "$HELD"
        fi
    fi
    if mounted "$mnt"; then
        # Démontage simple, puis paresseux : le montage, partagé, peut être copié dans l'espace de
        # noms d'une session (snap) qui le tient « occupé » ; le paresseux le détache quand même.
        if ! bounded 60 umount "$mnt" 2>/dev/null && ! bounded 60 umount -l "$mnt" 2>/dev/null; then
            echo "démontage refusé sans droits : à lancer par le porteur :" >&2
            echo "    sudo umount $mnt" >&2
            code=1
        fi
    fi
    remove_ours
    if [[ -d $state ]] && ! mounted "$mnt"; then
        rm -rf -- "$state"
    fi
    return "$code"
}

# Sortie de `up` en échec : message, puis `code` ; le piège EXIT défait tout.
fail() {
    local code="$1"
    shift
    echo "$*" >&2
    exit "$code"
}

# Piège EXIT de `up` : toute sortie autre que la réussite défait ce qui a été fait.
on_exit() {
    local code=$?
    if [[ $code -ne 0 ]]; then
        down "$STATE" || true
    fi
    exit "$code"
}

up() {
    STATE="$(realpath -m -- "$1")"
    local corpus="$2" export_dir="$STATE/export" mnt="$STATE/mnt"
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
    if ! fstab_has "$mnt"; then
        echo "/etc/fstab n'autorise pas le montage de $mnt : à ajouter par le porteur (une fois), la ligne :" >&2
        echo "    $(fstab_line "$mnt")" >&2
        echo "(elle est aussi imprimée par : cargo xtask measure --nfs-fstab-line)" >&2
        exit "$PRIVILEGE"
    fi
    sweep "$STATE"
    trap on_exit EXIT
    trap 'fail 1 "partage NFS : interrompu"' INT TERM
    mkdir -p "$export_dir" "$mnt"
    echo "$PPID" >"$STATE/owner.pid.tmp" && mv -f "$STATE/owner.pid.tmp" "$STATE/owner.pid"
    ln "$corpus/uhd_big.ts" "$export_dir/uhd_big.ts" ||
        fail 1 "lien physique de uhd_big.ts impossible : ÉTAT ($STATE) doit être sur le système de fichiers du corpus"
    ln "$corpus/ts_ref.ts" "$export_dir/ts_ref.ts" || fail 1 "lien physique de ts_ref.ts impossible"
    cp "$corpus/ts_cbr25.ts" "$export_dir/trunc.ts"
    if [[ -n "$(bounded 30 docker ps -aq --filter "name=^${CONTAINER}\$")" ]]; then
        fail 1 "un conteneur $CONTAINER sans l'étiquette $LABEL existe : il n'est pas de ce script, rien n'est retiré"
    fi
    if ! bounded 60 docker network create --label "$LABEL" --subnet "$SUBNET" "$NETWORK" >/dev/null; then
        local nets taken
        nets="$(bounded 30 docker network ls -q 2>/dev/null)" || nets=""
        # shellcheck disable=SC2086  # une liste d'identifiants, séparés par des espaces
        taken="$([[ -z $nets ]] || bounded 30 docker network inspect -f '{{range .IPAM.Config}}{{.Subnet}} {{end}}' $nets 2>/dev/null)" || taken=""
        if grep -qw -- "$SUBNET" <<<"$taken"; then
            fail 1 "sous-réseau $SUBNET déjà pris par un autre réseau Docker (docker network ls) : le libérer ou en choisir un autre (SUBNET, SERVER_IP du script et ligne fstab)"
        fi
        fail 1 "réseau Docker non créé"
    fi
    bounded 120 docker run -d --name "$CONTAINER" --label "$LABEL" --privileged --network "$NETWORK" --ip "$SERVER_IP" \
        -v "$export_dir:/export:ro" -e SHARED_DIRECTORY=/export "$IMAGE" >/dev/null ||
        fail 1 "conteneur $IMAGE non lancé"
    if ! bounded 30 docker exec "$CONTAINER" tc qdisc add dev eth0 root netem delay "${DELAY_MS}ms"; then
        fail "$PRIVILEGE" "latence non posée (module sch_netem ?) : à lancer par le porteur : sudo modprobe sch_netem"
    fi
    echo "serveur NFS : $SERVER_IP ($CONTAINER), latence ${DELAY_MS} ms ; montage sur $mnt"
    local ok=0
    local out
    for _ in $(seq 1 30); do
        if out="$(bounded 30 mount "$mnt" 2>&1)"; then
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
        fail "$PRIVILEGE" "montage NFS refusé sans droits ($out). Le porteur peut, pendant que le conteneur tourne :
    sudo mount -t nfs4 -o $MOUNT_OPTS $SERVER_IP:/ $mnt
  (puis sudo umount $mnt à la fin), ou vérifier la ligne /etc/fstab (option user) :
    $(fstab_line "$mnt")"
    fi
    echo "attente de la fin de la période de grâce NFSv4 (au plus 150 s)"
    bounded 150 sh -c ': < "$1"' sh "$mnt/ts_ref.ts" || fail 1 "période de grâce NFSv4 non levée en 150 s"
    printf 'MOUNT=%s\nSERVER=%s\n' "$mnt" "$export_dir" >"$STATE/share.env"
    trap - INT TERM EXIT
    echo "partage NFS prêt : $mnt (lecture seule), exporté depuis $export_dir"
}

case "${1:-}" in
    up) [[ $# -eq 3 ]] || usage; up "$2" "$3" ;;
    down) [[ $# -eq 2 ]] || usage; down "$2" ;;
    *) usage ;;
esac
