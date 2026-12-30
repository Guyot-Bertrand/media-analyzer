# M8g — copie locale à noms choisis par l'application : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development, tâche par tâche : un agent neuf par tâche, une relecture par tâche, puis une relecture globale (Tâche 13). Les étapes se cochent (`- [ ]`).

**Objectif :** la copie locale d'un contenu HLS ou DASH ne porte que des noms fabriqués par l'application, se lit sans sortir de son dossier par tout lecteur, et donne dans l'application les mêmes résultats que le contenu en ligne.

**Architecture :** `ma-open/src/ott/copy/` reçoit trois briques pures ou étroites : fabricant de noms (`names`), table de correspondance (`table`), dossier confiné (`dir`, tout par descripteur). Deux réécritures (`hls`, `mpd`) ne laissent dans un manifeste que des noms fabriqués ou des adresses absolues. À l'ouverture, l'application lit les manifestes **reçus** (`origine/`) sous leurs vraies adresses ; un résolveur (`CopyResolver`) traduit chaque adresse en fichier par la table. L'analyse ne sait donc pas qu'elle lit une copie, d'où des messages identiques. L'ancien rangement `<hôte>/<chemin>` et ses gardes sont supprimés dans le même lot.

**Pile :** Rust 2024, React + TS, Fluent, Vitest, Playwright. **Aucun paquet nouveau dans `Cargo.lock`** : `rustix` 1.1.6 (`fs`) et `sha2` 0.11 y sont déjà, et deviennent des dépendances directes de `ma-open`.

**Spec :** `docs/superpowers/specs/2026-12-28-m8g-copie-noms-surs-design.md` (approuvée). Exigences : `requirements/m8/copie-noms-surs.yaml` (7, validées) ; `NET.DL.01` à `03` dans `requirements/m8/telechargement.yaml`, à mettre à jour (Tâche 12). Limites réglées : `docs/05-feuille-de-route-mvp.md`, « Reports de M8d », points « Réglé par M8g ».

**Point de départ :** plan écrit le 2026-12-29 d'après `feat/m8f` à 8c08fba8, pendant l'exécution de M8f. **Exécution après la fusion de M8f puis de M8f-bis** ; la Tâche 0 recale noms et valeurs. Aucun numéro de ligne n'est donné.

## Contraintes globales

- Branche `feat/m8g`, tirée de `main` après la fusion de M8f-bis. **Fusion, étiquette, poussée et publication seulement avec l'accord explicite du porteur.**
- **Jamais accuser un flux conforme, et dire la vraie cause** : un fichier non copié, effacé ou modifié dans la copie est un fait de la copie, jamais un défaut du flux ni du serveur. Une ressource refusée par le serveur pendant la copie garde sa cause (statut, délai…).
- **Le moteur n'émet aucun texte.** `MsgDef`, textes dans `locales/{fr,en}/engine.ftl`, interface dans `ui.ftl`, toujours dans les deux langues. Français : U+00A0 avant « : », U+202F avant « ; », apostrophe ASCII. `cargo xtask i18n check` vert. Les mots-clés de la table et les noms de fichiers sont des données : les mêmes dans toutes les langues.
- **Contrat seulement agrandi** (`contract_only_grows`) : champs optionnels, variantes nouvelles, aucun retrait ; régénération dans la même tâche (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, puis `cargo xtask mock record`).
- **Alphabet des noms** : `a`–`z`, `0`–`9`, `-`, `_`, `.`. Rien du serveur, extension comprise ; seule exception voulue par la spec, l'hôte assaini dans le nom du dossier.
- **Aucune migration** : aucun code de compatibilité. Une ancienne copie est un manifeste local ordinaire.
- **Identifiants d'URL** : gardés et montrés partout (table, messages, fenêtres), **masqués dans les seuls journaux techniques** (`ma_core::mask_userinfo` dans tout `Debug` ou trace qui cite une URL ou une ligne de table).
- **Identité** : ni nom, ni machine, ni chemin `/home/<utilisateur>`, ni nom réel de fichier ou de serveur dans le code, les tests, les documents, les notes ou les commits. Exemples : `exemple.invalid`, `demo:motdepasse`.
- **Garde de charge** : toute commande lourde (compilation, tests, corpus, fuzz, mesures, CI, paquets) passe par `systemd-run --user --scope -p CPUQuota=900% -p MemoryMax=18G -p MemorySwapMax=0 -p TasksMax=6000 nice -n 10 timeout <s> <commande>`, **une suite à la fois**. Les commandes ci-dessous sont écrites sans ce préfixe ; il est toujours dû (`timeout` 1200 par défaut).
- Tests en local ; **aucun ne dépend d'Internet** : serveur de `ma-testkit` sur 127.0.0.1. Ciblés pendant les tâches ; CI complète aux Tâches 13 et 14 seulement. Tests d'interface sous `xvfb-run -a`. Disque : veille sous 50 Go, dossiers temporaires supprimés.
- **Entrées hostiles** (serveur, table, contenu du dossier) : aucune panique, boucle ni mémoire sans borne. Annulation en moins de 500 ms. Bornes de M8 inchangées (`PlanLimits`, `MAX_URI_BYTES`, `MAX_MISSING_LISTED`, budget d'octets).
- `unsafe_code = "forbid"` : `rustix` donne une interface sûre pour `openat2`, `renameat2`, `mkdirat`, `unlinkat`.
- `NET.DL.01` (fichier seul) : aucun changement de comportement, sauf le balayage au lancement.
- `#[covers("ID")]` ou `covers("ID", …)` sur chaque test d'exigence ; seule la Tâche 13 passe une exigence à `implemented`.
- Commits par chemins explicites, terminés par `Co-Authored-By: <nom du modèle> <noreply@anthropic.com>` : chaque agent met le nom de son propre modèle.

## Points d'attention pour la revue

1. **Fichier de la copie effacé ou tronqué après coup** : le message accuse la copie, ni le serveur ni le flux (Tâche 6, `altered_file_blames_the_copy`).
2. **Copie interrompue pendant qu'on l'élargit** : l'ancienne copie s'ouvre toujours, et dit qu'elle est incomplète (Tâche 8, `interrupted_extension_still_opens`).
3. **Dossier de la copie renommé ou déplacé en entier** : elle s'ouvre et se reprend comme avant ; la table ne contient aucun chemin absolu (Tâche 6, `moved_copy_still_opens`).
4. **Page d'erreur servie en 200, `HEAD` à longueur 0, coupure passagère pendant une relance** : le bon fichier déjà copié n'est pas perdu, maintenant que le remplacement vaut partout (Tâche 8, `transient_failure_keeps_the_good_file`).
5. **Un `correspondance.txt` étranger à côté d'un manifeste ordinaire** : le manifeste s'ouvre ; seule une table qui porte notre première ligne peut faire refuser (Tâche 6, `unrelated_text_file_is_not_a_table`).

## Choix de ce plan

- **G1 · Noms.** Dossier : `<hôte assaini>-<AAAA-MM-JJ>` (date **locale**, envoyée par l'interface ; sans aucune dépendance nouvelle), hôte en 60 octets au plus, tout caractère hors alphabet remplacé par `-`, port compris, sans `-` ni `.` au début ni à la fin ; `-2`, `-3`… si le nom est pris. Dedans : `master.m3u8`, ou `index.m3u8` pour une playlist média ouverte seule, ou `manifest.mpd` ; groupes `v` vidéo, `a` audio, `i` playlist I-frame, `t` texte, `m` images, `o` autre, suivis du rang dans le manifeste (à partir de 1), **quel que soit le choix** : élargir ne renomme rien.
- **G2 · Une adresse, un nom.** En HLS, une ressource citée par plusieurs playlists est rangée avec la première, les autres y vont par `../v1/…`. En DASH, un dossier par **modèle développé** (`@media` et `@initialization` résolus, `$RepresentationID$` et `$Bandwidth$` remplacés, `$Number$` et `$Time$` laissés) : deux Period au même modèle partagent leur dossier. Si deux modèles différents désignent par exception la même adresse, elle a deux noms et deux lignes ; la recherche prend la première.
- **G3 · DASH : réécrire, jamais développer segment par segment.** Le segment s'appelle `seg-$Number%05d$.<ext>` ou `seg-$Time$.<ext>` (les deux variables présentes : `$Number$`). L'identifiant de Representation n'est jamais employé dans un nom. Chaque Representation copiée reçoit `<BaseURL>v1/</BaseURL>`, sans saut de ligne. Le texte hérité est fabriqué ; là où il ne convient pas à une Representation (non copiée, autre extension), elle reçoit ses propres attributs. **Vérifié le 2026-12-29 avec FFmpeg 6.1.1** : `BaseURL` par Representation sous un modèle d'`AdaptationSet`, surcharge de `@media` et `@initialization` par la Representation, `SegmentList` : 150 images lues sur 150 dans les trois cas.
- **G4 · Règle de sortie unique.** Dans un manifeste réécrit, toute URI est soit un texte que nous avons fabriqué, soit une adresse absolue `http(s)`, soit `media-analyzer-refused:`. Aucun texte relatif du serveur ne reste, même « inoffensif ». Le contrôle final relit la sortie et n'admet rien d'autre.
- **G5 · Absent, non copié, distant.** Une ressource **choisie** mais non reçue (404, `EXT-X-GAP`…) a un nom local sans fichier et une ligne `absent` avec sa cause. Une variante HLS ou une Representation DASH **non choisie** n'a pas de ligne : à l'ouverture de la copie elle est dite « non copiée », sans aucune requête au serveur, et reste une adresse absolue dans le manifeste réécrit, pour les autres lecteurs seulement. `distant` : adresses que la copie laisse volontairement en ligne (clés, données de session, pilotage, intercalaires).
- **G6 · Requête qui change à chaque segment (DASH).** Elle n'était distante que parce que le nom local venait de l'adresse. Avec un nom fabriqué, elle est **copiée** comme une autre (confirmé, spec à jour).
- **G7 · Extension d'après le type.** DASH : `@mimeType`, `@codecs`. HLS : avec `EXT-X-MAP`, `m4s` ; sinon la tête du premier segment disponible de la playlist (512 octets, une requête par playlist, dans le plan du lancement, `probe` vrai, jamais dans celui de la fenêtre), à défaut l'extension de l'adresse si elle est dans la liste fermée, à défaut `ts`. Importante : FFmpeg n'ouvre que des extensions connues, et ses versions récentes refusent une extension contraire au contenu.
- **G8 · Confinement.** `openat2` avec `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS`. **Repli** (`ENOSYS`, `EPERM`, `EINVAL`, `EOPNOTSUPP`) : `openat` dossier par dossier avec `O_NOFOLLOW | O_DIRECTORY`, suffisant puisque nos noms ont au plus deux étages, plus un contrôle que le sous-dossier est sur le même système de fichiers. Limite dite dans `INSTALL.md` : le repli ne voit pas un montage du même système de fichiers, et aucun des deux ne distingue un lien dur.
- **G9 · Verrou** sur le fichier `.verrou` de la copie, gardé après usage. Système de fichiers sans verrou : la copie se fait, et la garantie entre deux instances ne vaut pas (limite dite) ; le balayage n'y supprime rien.
- **G10 · Choix cumulé.** Relancer avec un autre choix étend : la table garde l'union, rien n'est retiré.
- **G11 · Quel dossier reprendre.** Table valide, même adresse demandée à l'octet près (identifiants et requête compris), mêmes empreintes pour tous les manifestes communs. Sinon, nouvelle copie au nom du jour (date locale) : « -2 » le même jour, la nouvelle date un autre jour.
- **G12 · Caractères de la destination.** Refus, avec la cause : « # », « ? », et tout ce que le code refuse aujourd'hui parce que FFmpeg lit mal le chemin : « & » suivi plus loin d'un « ; », dossier qui, ses « & » retirés, serait vide, « . » ou « .. », « \ », caractère de contrôle, `$Number$` et semblables pour un MPD (« & » retirés compris), dossier qui se lit « .. » une fois décodé. Copie DASH : les autres « & » et « $$ » donnent un avertissement. HLS : aucun changement (mêmes refus qu'aujourd'hui, aucun avertissement).

## Forme de la table

`correspondance.txt`, UTF-8, LF, champs séparés par une tabulation. Une URL sérialisée n'en contient jamais, ni saut de ligne.

```
media-analyzer correspondance 1
etat	en-cours
format	dash
adresse	https://demo:motdepasse@exemple.invalid/live/a.mpd
copie	1798502400000000000
direct	non
choix	reps=0.0.0,0.0.1	audio=1	text=0	images=0
manifeste	manifest.mpd	origine/manifest.mpd	<sha256, 64 chiffres>	https://…/a.mpd	https://…/final/a.mpd
--
copie	v1/init.mp4	812	https://…/init-1.mp4	=
absent	v1/seg-00004.m4s	http-404	https://…/4.m4s	=
distant	-	-	https://…/cle	=
```

- `etat` : `en-cours` ou `finie`. `copie` (en-tête) : début de la copie, nanosecondes depuis 1970, qui vaut aussi heure des fenêtres d'un MPD dynamique. `direct` : `oui` ou `non`. `choix` HLS : `variants=*` ou des rangs, `audio`, `iframe`. `=` : adresse finale identique à la demandée.
- Causes : `http-<statut>`, `injoignable`, `delai`, `certificat`, `protocole`, `trop-grand`, `pas-un-media`, `refuse`, `illisible`, `emplacement`, `lacune` (`EXT-X-GAP`). Table `en-cours` seulement : `attendu`, pas encore reçu.
- Bornes : en-tête 1 Mio ; corps 256 Mio, ligne 9 Kio, 1 100 000 lignes. Au-delà : invalide.

## Structure des fichiers

| Fichier | Rôle |
|---|---|
| `crates/ma-open/src/ott/copy/names.rs` (nouveau) | alphabet, nom du dossier, groupes, extensions, attribution ; pur |
| `crates/ma-open/src/ott/copy/table.rs` (nouveau) | lecture, écriture, validation de la table ; pur |
| `crates/ma-open/src/ott/copy/dir.rs` (nouveau) | dossier confiné : créer, verrouiller, écrire, remplacer, lire, lister |
| `crates/ma-open/src/ott/copy/hls.rs` | réécriture d'une playlist ; le jugement des lignes ambiguës reste |
| `crates/ma-open/src/ott/copy/mpd.rs` | réécriture d'un MPD, refaite ; `crates/ma-dash/src/reps.rs` (nouveau) donne la place des Representations |
| `crates/ma-open/src/ott/copy/open.rs` (nouveau) | trouver une copie, `CopyResolver` |
| `crates/ma-open/src/ott/copy/resume.rs` (nouveau) | copie à reprendre, balayage |
| `crates/ma-open/src/ott/copy/{dash,place}.rs`, `copy.rs` | plans, exécution ; `copy.rs` (3 870 lignes) perd noms, confinement et mises de côté ; son exécution va dans `copy/run.rs` |
| `crates/ma-engine/src/{download,engine}.rs`, `api/download.rs` | dossier annoncé, reprise, bilan, ouverture par la table |
| `app/src/components/HlsCopyDialog/CopyFolderNote.tsx` (nouveau) | chemin complet et avertissement, communs aux deux fenêtres |
| `crates/ma-testkit/src/ffmpeg_trace.rs` (nouveau) | FFmpeg sous `strace` : fichiers ouverts, connexions |

---

### Task 0: recalage après M8f-bis

**Fichiers :** ce plan ; `docs/05-feuille-de-route-mvp.md`.

- [ ] Vérifier que M8f et M8f-bis sont fusionnés dans `main` et que plus aucun agent n'y travaille. Créer `feat/m8g` ; noter ce commit : base de la relecture globale. Commiter spec, exigences et ce plan (`docs(m8g): spec, exigences et plan`).
- **Points confirmés par le porteur le 2026-12-29** (rien à redemander) : requête DASH changeante copiée (G6) ; destination DASH, « & » suivi d'un « ; » et autres refus d'aujourd'hui maintenus, avertissement pour les autres « & » et « $$ » (G12) ; Representation non choisie « non copiée » sans requête (G5) ; date **locale** (G1) ; `NET.DL.01` modifiée, balayage d'un niveau dans les seuls dossiers créés par l'application (Tâches 8 et 12).
- [ ] Vérifier par `grep` chaque nom des blocs « Interfaces » et corriger le plan dans une section « Recalage » en fin de fichier. Relever : méthodes de `Resolver` et leurs enveloppes (`NetResolver`, `WholeFiles`, celle de `dash/control/head.rs`), variantes de `NetErrorKind`, `OpenError`, `MissingCause`, `RequestField`, usages de `cites_web`, `plan_locality`, `read_origin`, `CopyClock`, nombre de cibles de fuzz, dernier numéro de `docs/NN-*.md`.
- [ ] M8f-bis a créé un fabricant de noms pour l'export (`ma-engine/src/export/names.rs`). **Ne pas le partager** : il masque des noms dans un texte, celui-ci nomme des fichiers.
- [ ] Vérifier `strace` et `ffmpeg` sur la machine ; ajouter `strace` à `BUILD.md`. Commit `docs(m8g): plan recalé après M8f-bis`.

### Task 1: noms fabriqués

**Fichiers :** créer `copy/names.rs` ; modifier `copy.rs` (`mod names;`). Couvre `COPY.NAME.01` (unité).

**Interfaces, produit :**
```rust
/// Chemin relatif sous la copie : un ou deux segments de l'alphabet, 64 octets au plus chacun,
/// ni « . » ni « .. », aucun point en tête.
pub struct LocalName(String);
impl LocalName { pub fn parse(s: &str) -> Option<LocalName>; pub fn as_str(&self) -> &str;
                 pub fn from(&self, manifest: &LocalName) -> String; }      // « seg.ts », « ../a1/seg.ts »
pub struct CopyDate(String);                                                // « AAAA-MM-JJ »
impl CopyDate { pub fn parse(s: &str) -> Option<CopyDate>;                  // date locale de l'interface, forme stricte
                pub fn utc(unix_ns: i128) -> CopyDate; }                    // repli : client qui n'envoie pas de date
pub struct CopyName(String);                                                // nom du dossier, un segment
impl CopyName { pub fn new(url: &Url, date: &CopyDate) -> CopyName; pub fn parse(s: &str) -> Option<CopyName>;
                pub fn numbered(&self, n: u32) -> CopyName; pub fn as_str(&self) -> &str; }   // n ≥ 2 : « -n »
pub enum Group { Video, Audio, IFrame, Text, Image, Other }                 // v a i t m o
pub enum Media { Ts, Segment, Mp4, Aac, Ac3, Eac3, Mp3, Vtt, Ttml, WebM, Jpeg, Png, Other }
impl Media { pub fn ext(self) -> &'static str; pub fn of_head(b: &[u8]) -> Option<Media>;
             pub fn of_mime(mime: Option<&str>, codecs: Option<&str>) -> Media; pub fn of_url(u: &Url) -> Option<Media>; }
pub enum Role { Init, Segment, Whole }
/// Attribue un nom par adresse ; amorcé par une table, il garde tous ses noms.
pub struct Names { /* … */ }
impl Names { pub fn new() -> Names; pub fn seeded(entries: impl Iterator<Item = (Url, LocalName)>) -> Names;
  pub fn folder(&mut self, group: Group, rank: u32) -> String;              // « v1 » ; dossier pris : rang libre suivant
  pub fn name(&mut self, folder: &str, role: Role, media: Media, url: &Url) -> LocalName; }
```
Extensions, dans l'ordre de `Media` : `ts m4s mp4 aac ac3 eac3 mp3 vtt ttml webm jpg png bin`. `Init` : `init.mp4`, puis `init-2.mp4`… ; `Segment` : `seg-00001.<ext>` dans l'ordre d'arrivée du dossier ; `Whole` : `media.<ext>`. Les fragments d'URL sont ignorés pour comparer deux adresses.

- [ ] **Étape 1, tests (ÉCHEC attendu : module absent)** ; `let d = CopyDate::parse("2026-12-29").unwrap();` (refusés : « 2026-1-2 », « 2026-13-01 », « ../2026 ») :
```rust
assert_eq!(CopyName::new(&u("https://CDN.Exemple.invalid:8443/x"), &d).as_str(), "cdn.exemple.invalid-8443-2026-12-29");
assert_eq!(CopyName::new(&u("http://[2001:db8::1]/x"), &d).as_str(), "2001-db8--1-2026-12-29");
for bad in ["", ".", "..", "../x", "a/../b", "/x", "a//b", "a/b/c", "A.ts", "x y", "x#1", "x?1", "é", "a\\b", ".cache", "a\nb"] {
    assert!(LocalName::parse(bad).is_none(), "{bad:?}");
}
assert_eq!(name("a1/seg-00001.ts").from(&name("v2/index.m3u8")), "../a1/seg-00001.ts");
assert_eq!(name("v2/seg-00001.ts").from(&name("v2/index.m3u8")), "seg-00001.ts");
```
  et : `same_url_same_name` (fragment ignoré, requête comptée) ; `seeded_names_never_change` ; `hostile_urls_leave_no_trace` : 10 000 adresses tirées au sort avec graine (« .. », « # », « ? », « & », « $$ », Unicode, noms de 4 Kio), chaque nom relu par `parse`, tous distincts ; `media_from_head` (TS, ADTS, AC-3, `moof`, WebVTT, JPEG).
- [ ] **Étape 2 :** implémenter ; `cargo nextest run -p ma-open copy::names` : PASS ; commit `feat(ma-open): noms fabriqués d'une copie locale`.

### Task 2: table de correspondance

**Fichiers :** créer `copy/table.rs`, `fuzz/fuzz_targets/copy_table.rs` ; modifier `crates/ma-open/Cargo.toml` (`sha2`), `fuzz/Cargo.toml`, `xtask/src/fuzz.rs`. Couvre `COPY.TABLE.01` (unité).

**Interfaces, consomme :** `LocalName`, `CopyName`. **Produit :**
```rust
pub const TABLE: &str = "correspondance.txt";
pub struct Head { pub done: bool, pub format: ManifestKind, pub url: Url, pub at: MpdTime, pub live: bool,
                  pub choice: TableChoice, pub manifests: Vec<ManifestLine> }
pub enum TableChoice { Hls(CopyChoice), Dash(DashCopyChoice) }
impl TableChoice { pub fn covers(&self, o: &TableChoice) -> bool; pub fn union(&self, o: &TableChoice) -> TableChoice; }
pub struct ManifestLine { pub local: LocalName, pub original: LocalName, pub sha256: [u8; 32], pub url: Url, pub last: Url }
pub enum Entry { Copied { local: LocalName, len: u64, url: Url, last: Url },
                 Absent { local: LocalName, why: Why, url: Url, last: Url },
                 Remote { url: Url }, Expected { local: LocalName, url: Url } }
pub enum Why { Net(NetErrorKind), NotMedia, Unreadable, Place, Gap }        // trop-grand, refuse : NetErrorKind
pub struct Table { pub head: Head, pub entries: Vec<Entry> }
pub enum TableFault { Version, TooLarge, Line { line: u32 }, Name { line: u32 }, Duplicate { line: u32 }, Fingerprint, Link }
pub enum Read<T> { NotATable, Bad(TableFault), Good(T) }
pub fn read(r: impl BufRead) -> Read<Table>;   pub fn read_head(r: impl BufRead) -> Read<Head>;   // s'arrête à « -- »
pub fn write(t: &Table, w: impl Write) -> std::io::Result<()>;
```
Première ligne absente ou autre que `media-analyzer correspondance <n>` : `NotATable`. `<n>` ≠ 1 : `Bad(Version)`. Un nom local deux fois, un manifeste hors de `*.m3u8`/`*.mpd`, un original hors de `origine/`, une adresse autre que `http(s)` pour `copie` : `Bad`. `Debug` de `Head` et d'`Entry` masque les identifiants.

- [ ] **Étape 1, tests :** `round_trip` (chaque variante d'`Entry`, de `Why` et de choix) ; `tampered_tables_are_refused`, une altération par cas, avec le défaut et la ligne attendus :
```rust
for (from, to, fault) in [
    ("v1/init.mp4", "../../etc/passwd", Name { line: 10 }), ("v1/init.mp4", "/etc/passwd", Name { line: 10 }),
    ("v1/init.mp4", "v1/Init.mp4", Name { line: 10 }),      ("v1/init.mp4", "v1/seg-00004.m4s", Duplicate { line: 11 }),
    ("origine/manifest.mpd", "manifest.mpd", Name { line: 8 }), ("correspondance 1", "correspondance 2", Version),
    ("\t812\t", "\t-1\t", Line { line: 10 }),
] { assert_eq!(read_str(&GOOD.replace(from, to)), Read::Bad(fault), "{to}"); }
```
  `unrelated_text_is_not_a_table` ; `bounds_are_typed` (ligne, nombre de lignes, taille : `TooLarge`, sans allocation proportionnelle à la valeur annoncée) ; `credentials_kept_in_file_masked_in_debug` (`motdepasse` dans le fichier, absent de `{:?}`) ; `union_and_covers` (`None` = toutes).
- [ ] **Étape 2 :** implémenter ; cible `copy_table` : ne panique jamais, et `read(write(t)) == t` pour toute table acceptée ; 60 s. Commit `feat(ma-open): table de correspondance d'une copie`.

### Task 3: dossier confiné

**Fichiers :** créer `copy/dir.rs` ; modifier `crates/ma-open/Cargo.toml` (`rustix`, `fs`), `crates/ma-io/src/source.rs`. Couvre `COPY.SAFE.01`.

**Interfaces, produit :**
```rust
pub enum Confinement { Kernel, Walk }
pub struct CopyDir { /* descripteur du dossier, chemin montré */ }
pub enum DirError { Link { path: PathBuf, outside: bool }, Occupied { path: PathBuf, folder: bool }, Busy { path: PathBuf }, Io(io::Error) }
impl CopyDir {
  pub fn create(dest: &Path, wanted: &CopyName) -> Result<(CopyDir, CopyName), DirError>;   // exclusif ; « -2 »… si pris
  pub fn open(path: &Path) -> Result<CopyDir, DirError>;       // le dernier dossier n'est jamais un lien
  pub fn lock(&self) -> Result<Option<CopyLock>, DirError>;    // Busy : autre instance ; None : pas de verrou ici
  pub fn read(&self, n: &LocalName) -> Result<File, DirError>; // fichier ordinaire seulement
  pub fn part(&self) -> Result<Part, DirError>;                // à la racine, verrouillé, nom de `part_name`
  pub fn commit(&self, p: Part, n: &LocalName, replace: bool) -> Result<(), DirError>;      // crée le sous-dossier ; sans `replace`, RENAME_NOREPLACE
  pub fn remove(&self, n: &LocalName) -> Result<(), DirError>;
  pub fn files(&self, max: usize) -> Result<Vec<String>, DirError>;   // « v1/x.ts », liens et dossiers inconnus compris
  pub fn shown(&self) -> &Path;
}
// ma-io : FileSource::from_file(file: File, shown: &Path) -> Result<FileSource, IoError>
```
`correspondance.txt`, `.verrou` et les fichiers partiels passent par les mêmes opérations (noms internes admis par `CopyDir`, refusés par `LocalName::parse`). Destination résolue une fois (`place::resolved`) avant `create` : les liens du chemin choisi par l'utilisateur sont suivis, aucun lien en dessous. Sans `RENAME_NOREPLACE` : `linkat` puis `unlinkat` ; sans lien dur : contrôle puis renommage, sous le verrou.

- [ ] **Étape 1, tests**, chacun pour `Kernel` **et** `Walk` (`CopyDir::with(Confinement)`, `#[cfg(test)]`) :
  - `link_planted_between_check_and_write` : crochet de test appelé juste avant `commit`, qui remplace `v1` par un lien vers un dossier témoin ; attendu `DirError::Link { outside: true, .. }`, témoin inchangé (liste, contenus, dates). Même essai pour `read`, `remove`, `part` et pour un lien à la place du fichier final.
  - `racing_links_never_escape` : un fil échange `v1` et un lien 2 000 fois pendant 2 000 écritures ; témoin toujours vide.
  - `unlisted_file_survives_commit` : sans `replace`, `Occupied` et contenu gardé ; avec, remplacé.
  - `two_locks_conflict` (deux descripteurs du même processus, puis deux processus) ; `name_taken_gets_a_number` (`-2`, `-3`, dossier, fichier ou lien à la place).
  - `fifo_is_never_opened_blocking`.
- [ ] **Étape 2 :** implémenter ; vérifier que `Kernel` est bien celui choisi sur la machine (`assert!` dans un test dédié, noyau ≥ 5.6). Commit `feat(ma-open): dossier de copie confiné par descripteur`.

### Task 4: réécriture HLS

**Fichiers :** `copy/hls.rs`, `copy/hls/tests.rs`. L'ancienne réécriture reste en place jusqu'à la Tâche 7. Couvre `COPY.PLAY.01` (HLS, unité).

**Interfaces, consomme :** `LocalName`. **Produit :**
```rust
pub(super) enum Fate { Local(LocalName), Remote, Refused }
pub(super) struct Localized { pub text: String, pub remote: Vec<Url>, pub refused: Vec<Url> }
/// `fate` : sort d'une URI résolue contre `base` (URL finale) ; `at` : nom local de la playlist.
pub(super) fn localize(text: &str, base: &Url, at: &LocalName, fate: &dyn Fn(&Url) -> Fate,
                       room: &mut u64, cancel: &AtomicBool) -> Result<Localized, CopyError>;
```
Balises copiées : `COPIED_URI_TAGS` et lignes d'URI ; distantes : les autres URI de balise et `REMOTE_URI_ATTRS`, écrites absolues. `line` et `stays_remote` restent (CR, NUL, blancs de tête, attributs cachés, protocoles imbriqués) ; `plain`, `reserved` et `classify` disparaissent en Tâche 7. Contrôle final sur la sortie (G4).

- [ ] **Étape 1, tests :** `every_copied_uri_is_a_local_name` :
```rust
let out = localize("#EXTM3U\r\n#EXT-X-MAP:URI=\"https://b.invalid/i%231.mp4\"\r\n#EXTINF:2,\r\n../a&b/s?x=1#f\r\n#EXT-X-ENDLIST\r\n", …);
assert_eq!(out.text, "#EXTM3U\r\n#EXT-X-MAP:URI=\"init.mp4\"\r\n#EXTINF:2,\r\nseg-00001.m4s\r\n#EXT-X-ENDLIST\r\n");
```
  `lines_and_endings_unchanged` (LF, CRLF, sans fin de ligne finale) ; `keys_steering_interstitials_stay_absolute` ; `unchosen_variant_is_absolute` ; `file_uri_is_refused` ; `gap_segment_has_a_local_name` ; `shared_audio_goes_through_parent` (`../a1/…`). Reprendre comme oracle le lecteur naïf existant (`naive_opened`) : `random_playlists_stay_inside` et les cas hostiles des tests actuels, sur la nouvelle fonction.
- [ ] **Étape 2 :** implémenter ; tests ciblés PASS ; commit `feat(ma-open): playlist réécrite en noms fabriqués`.

### Task 5: réécriture DASH

**Fichiers :** créer `crates/ma-dash/src/reps.rs`, `crates/ma-dash/tests/reps.rs`, `copy/mpd/localize.rs` ; `copy/mpd/tests.rs`. Couvre `COPY.PLAY.01` (DASH, unité).

**Interfaces, produit :**
```rust
// ma-dash
pub struct RepPlace { pub rep: RepRef, pub prefix: String /* « mpd: » ou vide */, pub open: Range<usize>, pub self_closing: bool,
  pub insert: usize /* place d'une BaseURL, selon l'ordre du schéma */, pub base: Option<Range<usize>>, pub template_attrs: Option<usize> }
pub fn mpd_reps(text: &str, cancelled: &mut dyn FnMut() -> bool) -> Option<Result<Vec<RepPlace>, DashError>>;
// ma-open
pub(super) enum RepFate { Local { folder: String, media: Media }, Remote, Refused }
pub(super) fn localize(text: &str, model: &Mpd, base: &Url, fates: &HashMap<RepRef, RepFate>,
                       room: &mut u64, cancel: &AtomicBool) -> Result<Localized, CopyError>;
/// Clé d'un dossier (G2) : modèles résolus, identifiant et débit remplacés, `$Number$` et `$Time$` laissés.
pub(super) fn pattern(model: &Mpd, base: &Url, rep: RepRef) -> Option<String>;
```

| Adressage d'une Representation copiée | Écrit |
|---|---|
| `SegmentTemplate`, avec ou sans `SegmentTimeline` | `BaseURL` `v1/` ; `media="seg-$Number%05d$.m4s"` ou `seg-$Time$.m4s`, `initialization="init.mp4"` |
| modèle sans variable de segment | `media="media.<ext>"` |
| `SegmentList` | `BaseURL` `v1/` ; `SegmentURL@media="seg-00001.m4s"` par adresse distincte ; sans `@media`, `BaseURL` `v1/media.mp4` |
| `SegmentBase`, ou `BaseURL` seule | `BaseURL` `v1/media.mp4` ; `@sourceURL` d'init ou d'index : `v1/init.mp4` ou le fichier lui-même |
| `@index`, `@bitstreamSwitching` | retirés du calcul comme aujourd'hui : ressource absente, nom local fabriqué |

`BaseURL` de MPD, Period et AdaptationSet : `./` ; secondes `BaseURL` : absolues. Representation non choisie (`RepFate::Remote`) : attributs ou `BaseURL` absolus dans la Representation elle-même, pour les autres lecteurs ; une requête changeante ne rend jamais une Representation distante (G6). `SegmentList` ou `SegmentBase` hérité par des Representations de sorts différents : copie de l'élément dans chaque Representation, sauts de ligne remplacés par des espaces. Adressage incalculable ou modèle invalide : `Refused`, dit « non copiable » avec la raison. Une insertion ne contient jamais de saut de ligne.

- [ ] **Étape 1, tests :** `places_match_the_model` : sur chaque MPD du corpus et des tests de `ma-dash`, `mpd_reps` donne les mêmes `RepRef` que `parse`, y compris avec un préfixe d'espace de noms et `<Representation …/>`. `rewritten_mpd_designates_the_planned_files` : le MPD réécrit, relu par `ma_dash::parse` sous une base fictive, donne pour chaque Representation copiée, segment par segment, le nom que `Names` attribue, et les mêmes instants et durées que l'original (tous les adressages du corpus, plusieurs Period, timeline avec `S@r`). `no_server_text_remains` :
```rust
for uri in ma_dash::mpd_uris(&out.text)? { let v = uri_value(&out.text[uri.range], uri.attr.is_some()).unwrap();
    assert!(fabricated.contains(&v) || v.starts_with("https://") || v.starts_with("http://") || v.starts_with(REFUSED_URI), "{v}"); }
```
  `element_lines_unchanged` ; `mixed_choice_overrides_in_the_representation` ; `ids_with_hash_and_dollars_are_never_in_a_name` ; `changing_query_is_copied` (G6) ; `two_periods_share_one_folder` ; `random_mpds_stay_inside` (générateur et lecteur naïf actuels) ; `bounded_and_cancellable` (200 000 `SegmentURL`, constantes d'aujourd'hui).
- [ ] **Étape 2 :** implémenter ; tests ciblés PASS ; commits `feat(ma-dash): place des Representations dans le texte`, `feat(ma-open): MPD réécrit en noms fabriqués`.

### Task 6: ouvrir une copie par sa table

**Fichiers :** créer `copy/open.rs`, `crates/ma-open/tests/copy_open.rs` ; modifier `crates/ma-io/src/lib.rs`, `crates/ma-open/src/registry.rs`, `ott/{mod,hls,segmented,manifest,reconstruct}.rs`, `ott/dash/{mod,copied,control,variant}.rs`, `ott/dash/control/head.rs`, `ott/whole_files.rs`, `messages.rs` ; `crates/ma-engine/src/{engine,convert,ott}.rs`, contrat, `engine.ftl`, `app/src/i18n/errors.ts`. Couvre `COPY.OPEN.01`, `COPY.TABLE.01`.

**Interfaces, consomme :** `table::read`, `CopyDir::{open, read}`. **Produit :**
```rust
pub struct LocalCopy { pub dir: CopyDir, pub head: Head, /* index adresse → entrée */ }
pub enum Found { Ordinary, Copy(Arc<LocalCopy>) }
/// `path` : manifeste racine, playlist réécrite, ou original sous `origine/` ; table cherchée dans son dossier puis un étage plus haut.
pub fn find(path: &Path) -> Result<Found, OpenError>;               // OpenError::CopyTable(TableFault)
pub enum State<'a> { Local(&'a LocalName, u64), Absent(&'a Why), Remote, NotCopied }
impl LocalCopy { pub fn state(&self, u: &Url) -> State<'_>; pub fn original(&self, m: &LocalName) -> Result<(Vec<u8>, Url, Url), OpenError>; }
pub struct CopyResolver { /* Arc<LocalCopy>, NetResolver::remote */ }   // impl Resolver, stoppable compris
// trait Resolver, défauts inchangés pour les autres :
fn reads_locally(&self, u: &Url) -> bool;      fn final_url(&self, u: &Url) -> Option<Url>;
// ma-io : NetErrorKind::{NotCopied, CopyAltered}
```
Règles : `Local` → fichier, `CopyAltered` s'il manque ou si sa taille n'est plus celle de la table ; `Absent(Net(k))` → la même `IoError::Net { kind: k }` qu'en ligne ; autres `Absent` et adresse inconnue → `NotCopied` ; `Remote` seul → requête. Empreinte d'un original différente : `TableFault::Fingerprint`. L'emplacement montré (titre, récents) reste le fichier ouvert ; variantes, segments et messages citent les adresses d'origine. Une Representation non choisie (aucune ligne dans la table) est « non copiée » à l'ouverture (`dash-rep-not-copied`, `online` = `no`), sans aucune requête, comme une variante HLS : `dash/copied.rs` le demande au résolveur, jamais au schéma de l'adresse. Reconstitution désactivée sur une copie : aucune requête, aucun segment dit « introuvable ». Heure d'un direct : `head.at`. `plan_locality`, `cites_web` et `read_manifest` demandent au résolveur au lieu de regarder le schéma. `Voir l'original` : `has_original` vaut `Some(false)`, le texte montré **est** l'original.

Messages : `open-copy-table` (paramètres `fault`, `line`), `ott-local-copy-partial` (Info : copie interrompue, la relancer la complète), `net` : genres `not_copied` et `copy_altered` dans chaque sélecteur qui énumère les genres réseau.

- [ ] **Étape 1, tests**, sur une copie écrite par un petit constructeur du test (`CopyDir`, `table::write`, réécritures des Tâches 4 et 5), sans télécharger : `copy_opens_without_any_request` (journal du serveur vide) ; `unknown_address_is_not_copied_without_request` ; `only_remote_entries_go_online` ; `unchosen_representation_is_not_copied_without_request` (DASH, choix partiel : message « non copiée », journal du serveur vide) ; `absent_keeps_its_cause` (404 : même message qu'en ligne) ; `altered_file_blames_the_copy` (effacé, tronqué, remplacé par un lien) ; `moved_copy_still_opens` ; `child_playlist_and_original_open_through_the_table` ; `no_table_is_an_ordinary_manifest` ; `unrelated_text_file_is_not_a_table` ; `tampered_table_reads_nothing_outside` (chaque altération de la Tâche 2, plus `v1` ou un segment remplacé par un lien vers un témoin : refus ou `CopyAltered`, contenu du témoin jamais lu) ; `manifest_view_shows_the_original` ; `live_window_is_the_copy_time`.
- [ ] **Étape 2 :** implémenter ; régénérer le contrat ; `cargo nextest run -p ma-open -p ma-engine` PASS ; commit `feat(ma-open, ma-engine): copie ouverte par sa table, manifestes d'origine analysés`.

### Task 7: plan et exécution de la copie, ancien rangement retiré

**Fichiers :** `copy.rs`, créer `copy/run.rs`, `copy/{dash,place}.rs` ; tests `crates/ma-open/tests/{ott_copy,dash_download,dash_copy_uris}.rs`, `crates/ma-engine/tests/download.rs` ; `crates/ma-engine/src/download.rs`. Couvre `COPY.NAME.01`, `COPY.SAFE.01`, `COPY.TABLE.01`, `COPY.PATH.01` (moteur).

**Interfaces, produit :**
```rust
pub struct CopyPlan { /* items : url, last, name: LocalName, kind, ranged ; pages : ManifestLine + texte réécrit + octets reçus ;
  choice: TableChoice ; remote: Vec<Url> ; reste d'aujourd'hui, sans rel, raw, replace ni manifest: PathBuf */ }
pub fn plan_hls(client: &HttpClient, url: &Url, choice: &CopyChoice, names: Names, probe: bool, cancel: &AtomicBool) -> Result<CopyPlan, CopyError>;
pub enum CopyTarget { New(CopyName), Existing(PathBuf) }              // New : nom daté par `CopyDate` (G1)
pub fn run_copy(client: &HttpClient, plan: &CopyPlan, dest: &Path, target: &CopyTarget, connections: usize,
                budget: &dyn CopyBudget, cancel: &AtomicBool, progress: &(dyn Fn(CopyProgress) + Sync)) -> Result<CopyOutcome, CopyError>;
pub struct CopyOutcome { pub folder: PathBuf, pub manifest: PathBuf, pub foreign: Vec<String>, pub foreign_more: u64, /* reste d'aujourd'hui */ }
pub enum PathRisk { Ampersand, Dollars }
pub fn check_destination(format: ManifestKind, dest: &Path) -> Result<Vec<PathRisk>, CopyError>;   // Location : refus (G12)
```
`plan_dash_sized` reçoit aussi `names: Names`.

Ordre d'écriture : dossier et `.verrou` ; originaux dans `origine/`, octets reçus ; table `en-cours`, où tout est `attendu` ; segments ; playlists réécrites, racine en dernier ; table `finie`. Table, originaux, réécrits et dossiers comptent dans le budget d'octets. Annulée ou manquant de place : fichiers complets gardés, table laissée `en-cours`. Échec avant le premier fichier : dossier vide retiré.

**Retirer :** `safe_rel`, `rel_segs`, `with_query`, `classify`, `reserved`, `rewrite_playlist`, `rewrite_at`, `confine*`, `set_aside`, `foreign_pages`, `in_copied_folder`, `refusal`, `original_path`, `read_original`, `read_origin`, `write_origin`, `ORIGIN_SUFFIX`, `ORIG_SUFFIX`, `MAX_REL_DEPTH`, `MAX_PLAN_DIRS` (**pas** les refus de destination de `place::check` et `mpd::check_location`, repris par `check_destination`, G12), `CopyPlan::replace`, l'ancienne réécriture du MPD, `OttManifest::{originals, copy_root}`. Les variantes de contrat devenues sans objet (`NameCollision`) restent.

- [ ] **Étape 1, tests :** `copy_has_the_expected_layout` (HLS à deux variantes et un rendu ; liste exacte des fichiers) ; `originals_are_byte_for_byte` (UTF-8 à BOM, UTF-16, Latin-1) ; `table_is_written_before_the_first_segment` (serveur qui retient le 1er segment : table présente, `en-cours`, toutes les lignes) ; `hostile_names_never_reach_the_disk` : serveur aux noms « .. », « # », « ? », « & », « $$ », Unicode, 255 octets, playlist et dossier homonymes ; tous les noms relus par `LocalName::parse`, rien hors de la copie ; `playlist_and_folder_of_the_same_name_are_copied` ; `extension_follows_the_content` (ADTS servi en `.ts` : `aac`) ; `hash_and_question_mark_are_refused` ; `ampersand_entity_stays_refused` (« a&amp;b », « x & y; », « & » seul dans un dossier : `Location`, rien écrit, HLS et DASH) ; `ampersand_warns_for_dash_only` (« Tom & Jerry », « R&D », « a$$b » : DASH, risque rendu et copie faite ; HLS : aucun risque) ; `second_instance_is_busy`.
- [ ] **Étape 2 :** trier les tests existants : un comportement encore dû (budget, annulation, parallélisme, `NotMedia`, chiffré, xlink, direct) est gardé sur la nouvelle disposition ; un test de l'ancien rangement est supprimé, avec sa raison au rapport. Aucun `#[ignore]`.
- [ ] **Étape 3 :** implémenter ; `/usr/bin/grep -rnE '\.orig\b|\.old-|media-analyzer-origin' crates` ne rend plus rien ; `cargo nextest run -p ma-open -p ma-engine` PASS ; commits par sujet, `feat(ma-open)!: copie à noms fabriqués, arborescence du serveur retirée`.

### Task 8: reprise, nouvelle copie, balayage

**Fichiers :** créer `copy/resume.rs`, `crates/ma-open/tests/copy_resume.rs` ; `copy/run.rs`, `crates/ma-engine/src/download.rs`. Couvre `COPY.RESUME.01`.

**Interfaces, produit :**
```rust
pub struct Candidate { pub path: PathBuf, pub head: Head }
pub fn candidates(dest: &Path, url: &Url) -> Vec<Candidate>;        // 1er étage, table valide, plus récente d'abord ; en-têtes seuls
pub fn same_manifests(plan: &CopyPlan, head: &Head) -> bool;        // empreintes des manifestes communs
pub fn sweep_copies(dest: &Path);                                   // après `sweep_dead_parts(dest)`
```
Déroulé au lancement : plan du choix ; premier candidat aux mêmes manifestes ; si son choix n'est pas compris dans le nouveau, plan de l'union, comparé à nouveau ; `Names::seeded` par sa table. Candidat verrouillé : `CopyError::Busy`, jamais une seconde copie en silence. Au plus 10 000 dossiers examinés.

Fichier **listé** : comparé par `HEAD` comme aujourd'hui, remplacé partout si sa taille a changé. Dette « m2 » de `docs/05` réglée ici, car le remplacement vaut maintenant aussi dans Téléchargements : longueur 0 = taille non donnée ; l'ancien fichier n'est retiré que sur 404 ou 410, sinon il est gardé et compté non vérifié. Fichier **non listé** : jamais touché ; à une place attendue, la ressource est `Occupied` ; ailleurs, cité dans `CopyOutcome::foreign` (100 au plus, puis compte).

Balayage (un niveau, dans les seuls dossiers créés par l'application, `NET.DL.01`) : dans chaque sous-dossier direct à table valide, non verrouillé, les `.part` de la racine selon les règles de `sweep_dead_parts` ; un lien n'est jamais suivi.

- [ ] **Étape 1, tests :** `resume_skips_complete_files` (`GET` du journal : seuls les manquants) ; `wider_choice_extends_without_renaming` (noms, inœuds et dates des fichiers déjà là inchangés) ; `narrower_choice_removes_nothing` ; `changed_manifest_makes_a_second_copy` (`-2`, la première intacte, tous les segments redemandés ; direct de même) ; `changed_size_is_replaced_in_downloads` ; `transient_failure_keeps_the_good_file` (`HEAD` 0, page d'erreur en 200, 503, coupure) ; `unlisted_file_is_reported_and_kept` ; `interrupted_extension_still_opens` ; `killed_copy_is_swept_at_launch` (processus tué, table valide ; sans table valide, ou verrouillée : gardé) ; `other_credentials_are_another_address`.
- [ ] **Étape 2 :** implémenter ; tests ciblés PASS ; commit `feat(ma-open, ma-engine): reprise par la table, balayage des copies`.

### Task 9: contrat et textes du moteur

**Fichiers :** `crates/ma-engine/src/{download,engine,messages}.rs`, `api/{download,methods,error}.rs`, `contract/`, `locales/{fr,en}/engine.ftl`, `crates/ma-engine/tests/{contract,download}.rs`. Couvre `COPY.PATH.01`, `COPY.RESUME.01`.

**Interfaces, produit (contrat, tous optionnels) :**
```rust
pub struct CopyFolder { pub path: String /* complet */, pub name: String, pub resumed: bool, pub risks: Vec<CopyPathRisk> }
pub enum CopyPathRisk { Ampersand, Dollars }              // snake_case
// HlsCopyPlanView, DashCopyPlanView : folder: Option<CopyFolder>
// DownloadPlanRequest, DownloadDashPlanRequest : date: Option<String>  // date locale « AAAA-MM-JJ » ; relue par CopyDate::parse, sinon
//                                                        // InvalidRequest { date } ; absente : CopyDate::utc (hors interface)
// DownloadRequest : folder: Option<String>               // CopyFolder::name ; relu par CopyName::parse, sinon InvalidRequest { folder }
// DownloadInfo : folder: Option<String>, foreign: Option<Vec<String>>, foreign_more: Option<u64>
```
Le nom demandé est repris au lancement ; s'il est pris entre-temps, le suivant libre, et `DownloadInfo::folder` dit le vrai chemin dès que le dossier existe. `mpd_rewritten` et `master_rewritten` valent toujours vrai. Les champs `online` (plan DASH, bilan) restent au contrat et valent 0 : aucune Representation choisie ne reste distante (G6).

`engine.ftl`, texte français fixé :
```ftl
open-copy-table = Copie locale refusée : sa table « correspondance.txt » { $fault ->
    [version] vient d'une autre version de media-analyzer
    [too_large] dépasse la taille admise
    [name] contient, ligne { $line }, un nom de fichier que l'application n'a pas pu écrire
    [duplicate] cite deux fois le même fichier, ligne { $line }
    [fingerprint] ne correspond pas aux manifestes d'origine ; l'un d'eux a été modifié
    [link] est un lien symbolique, ou mène à un lien
   *[line] est illisible, ligne { $line }
}. Aucun fichier de la copie n'est lu. Refaites la copie.
download-copy-busy = Copie impossible : une autre copie s'écrit déjà dans « { $path } ». Attendez sa fin, ou annulez-la.
download-location-refused = Copie impossible : le chemin du dossier choisi contient « { $character } ». FFmpeg coupe le chemin à ce caractère : la copie serait illisible. Choisissez une autre destination.
```
`download-location-refused` garde ses autres causes (G12), chacune avec sa vraie raison (la phrase « FFmpeg coupe le chemin » ne vaut que pour « # » et « ? » ; « & » : le chemin est mal lu) ; la branche « adresse du serveur » disparaît. `download-occupied` ne parle plus de playlist et de dossier homonymes.

- [ ] **Étape 1, tests :** `plan_announces_the_folder_that_is_written` (chemin du plan = dossier du bilan, dans les deux destinations) ; `plan_says_resumed` ; `folder_taken_meanwhile_is_told` ; `folder_carries_the_date_sent` ; `bad_date_is_an_invalid_request` ; `bad_folder_name_is_an_invalid_request` (« ../x », « A », vide) ; `contract_only_grows` ; chaque `TableFault`, chaque risque et chaque erreur nouvelle a son texte dans les deux langues.
- [ ] **Étape 2 :** implémenter, régénérer contrat et enregistrements ; `cargo xtask i18n check` ; commit `feat(ma-engine): dossier annoncé, reprise et risques du chemin`.

### Task 10: interface

**Fichiers :** `app/src/components/{HlsCopyDialog,DashCopyDialog,DownloadPanel,OpenDialog,ManifestView}/`, créer `HlsCopyDialog/CopyFolderNote.tsx`, `locales/{fr,en}/ui.ftl` ; `app/tests/bridge/download.spec.ts`. Couvre `COPY.PATH.01`, `COPY.OPEN.01` (ui). Fenêtres existantes, sans passage par Claude Design.

`ui.ftl`, texte français fixé :
```ftl
copy-folder-new = Un dossier sera créé pour cette copie dans la destination choisie ; il recevra tous les fichiers :
copy-folder-resumed = Une copie de cette adresse existe déjà ; elle sera complétée dans son dossier :
copy-risk-ampersand = Le chemin contient « & » : FFmpeg, et les lecteurs qui l'emploient, peuvent lire un dossier voisin au lieu de cette copie. La copie reste possible.
copy-risk-dollars = Le chemin contient « $$ » : FFmpeg, et les lecteurs qui l'emploient, peuvent lire un dossier voisin au lieu de cette copie. La copie reste possible.
download-foreign = Fichiers trouvés dans le dossier de la copie sans en faire partie ; ils n'ont pas été touchés :
```
L'interface envoie la date **locale** dans les deux demandes de plan (`getFullYear`, `getMonth`, `getDate` ; jamais `toISOString`, qui est en UTC), sans paquet nouveau. Le chemin est entier, sélectionnable, coupé en son milieu s'il dépasse (infobulle entière), et présent **avant** que « Télécharger » soit actif. L'avertissement n'empêche rien ; le refus (« # », « ? », « & » suivi d'un « ; » et les autres cas de G12) est l'échec du plan, dit dans la fenêtre. Retirer `hls-copy-rewritten`, `dash-copy-rewritten` et `manifest-show-original*`, avec leur code ; adapter les infobulles de destination (« un fichier existant n'est jamais écrasé » ne vaut plus que pour un fichier seul).

- [ ] **Étape 1, tests Vitest :** `the full path is shown before the start` ; `the plan request carries the local date` (heure choisie près de minuit, où la date UTC diffère) ; `start sends back the announced folder` ; `a resumed copy says so` ; `the ampersand warning shows and does not block` ; `the panel tells the folder really used, and foreign files` ; `the original checkbox is gone for a copy`. Playwright : copie de `hls_cmaf` puis d'un MPD, chemin affiché, manifeste d'origine dans la vue Manifeste ; 1366 × 768, deux thèmes, fr et en.
- [ ] **Étape 2 :** implémenter ; `npm test`, puis `xvfb-run -a npx playwright test download.spec.ts dash.spec.ts` PASS ; commit `feat(ui): dossier de la copie annoncé, avertissements du chemin`.

### Task 11: acceptation

**Fichiers :** créer `crates/ma-testkit/src/ffmpeg_trace.rs`, `crates/ma-engine/tests/copy_corpus.rs`, `crates/ma-open/tests/copy_ffmpeg.rs`. Couvre `COPY.OPEN.01`, `COPY.PLAY.01`, `COPY.NAME.01`, `COPY.TABLE.01`.

**Interfaces, produit :**
```rust
pub struct Trace { pub opened: Vec<PathBuf>, pub tried: Vec<PathBuf>, pub connected: Vec<SocketAddr>, pub frames: u64 }
/// `strace -f -e trace=open,openat,openat2,connect ffmpeg -i <manifest> -map 0 -f null -` ; erreur claire si un outil manque.
pub fn ffmpeg_trace(manifest: &Path, timeout: Duration) -> anyhow::Result<Trace>;
```

- [ ] `every_corpus_manifest_gives_the_same_result` : pour chaque entrée `hls` et `dash` du corpus, y compris celles à défauts : ouverture en ligne, copie de tout, serveur **arrêté**, ouverture de la copie. Égaux : messages (identifiant, gravité, position, paramètres), listes d'images (type, PTS, DTS, taille), empreinte des images décodées 0, milieu, dernière. Seule liste d'exceptions, fermée et écrite dans le test : `ott-local-copy`, `ott-local-copy-live`, et les messages qui mesurent le réseau, un par un avec leur raison. Toute autre différence se corrige ou se présente au porteur ; jamais une exception de plus sans justification.
- [ ] `ffmpeg_reads_only_the_copy` : mêmes entrées, copie dans `<tmp>/a/b/copie`, témoins posés dans `<tmp>`, `<tmp>/a` et à côté sous les noms du serveur. Tout chemin sous `<tmp>` ouvert **ou essayé** est dans la copie ; aucune connexion si tout est copié ; `frames` égal à celui du manifeste servi. Choix partiel : connexions vers le seul port du serveur.
- [ ] `ffmpeg_and_hostile_servers` : noms hostiles de la Tâche 7, en HLS et dans tous les adressages DASH ; mêmes assertions.
- [ ] `tampered_table_through_the_engine` : chaque `TableFault` donne `open-copy-table`, sans lecture d'un témoin (suivi par `strace` d'un processus de test).
- [ ] Commit `test(copie): égalité avec le contenu en ligne, FFmpeg confiné`.

### Task 12: exigences, documentation, fuzz, mesures

**Fichiers :** `requirements/m8/telechargement.yaml`, `docs/INSTALL.md`, `docs/05-feuille-de-route-mvp.md`, `docs/<NN>-mesures-m8g.md`, `README.md`, `fuzz/fuzz_targets/copy_rewrite.rs`.

- [ ] **`NET.DL.02`** : description, « sous des noms choisis par l'application (COPY.NAME.01) » au lieu de l'arborescence du serveur. Remplacer les points sur `<destination>/<hôte>`, l'octet pour octet, `<nom>.orig`, la réécriture relative, la reprise (`.old-1`, remplacement dans l'espace de travail seulement), les liens et la limite, par des renvois à `COPY.*` et par : « Fichier listé d'une autre taille : remplacé, quelle que soit la destination. Longueur 0 ou non donnée : gardé, compté non vérifié. Retiré seulement si le serveur répond 404 ou 410. » Les autres points restent.
- [ ] **`NET.DL.03`** : de même ; retirer les points sur l'adresse du serveur refusée et la réécriture relative ; écrire G5, G6 et G12 ; retirer « reste distante (requête qui change à chaque segment) » et « si ses adresses sont restées distantes, elle s'ouvre en ligne » ; garder la limite de la copie **déplacée** et celle de « & » (hors les formes refusées) et « $$ ». **`NET.DL.01`** (critère « Arrêt brutal ») : le balayage descend d'un niveau, dans les seuls dossiers créés par l'application (table valide) ; « premier niveau seulement » est retiré.
- [ ] `INSTALL.md` : disposition de la copie, table (elle contient les adresses entières, identifiants compris : à savoir avant de la partager), reprise et « -2 », limite de la copie déplacée vers « # », « ? » ou « &…; », chemins refusés et avertissement « & » et « $$ » (G12), date locale du nom, limites de G8 et G9. Retirer `.orig` et `.old-N`.
- [ ] `docs/05` : chaque point « Réglé par M8g » barré avec le test qui le prouve ; un point non réglé est dit. Section « Reports de M8g ». Dette « m2 » barrée.
- [ ] Cible de fuzz `copy_rewrite` : playlist ou MPD quelconque, puis réécriture ; toute URI de la sortie respecte G4, lignes conservées. 10 minutes, `copy_table` autant.
- [ ] Mesures, sans seuil imposé, chiffres consignés : ouverture d'une copie de 200 000 segments, écriture et lecture de sa table, plan DASH de 200 000 segments, contre la version de la Tâche 0. Régression nette : la corriger avant la suite.
- [ ] `cargo xtask trace` sans exigence `COPY.*` orpheline ; commits par sujet.

### Task 12b: page d'accueil

Demande du porteur : l'écran d'accueil dit ce que l'application sait faire, à jour à chaque fin de jalon, et tient sur 1366 × 768.

**Fichiers :** `app/src/components/WelcomeScreen/WelcomeScreen.tsx` et ses tests, clés `welcome-*` de `locales/fr/ui.ftl` et `locales/en/ui.ftl`, références visuelles de l'accueil.

Quatre blocs : **conteneurs et sources** (TS/TTS 188, 192, 204, 208, SPTS et MPTS ; flux élémentaires bruts ; MP4, MOV, fMP4 et CMAF ; HLS ; DASH ; fichier local ou adresse HTTP(S), téléchargement puis ouverture) ; **codecs** (vidéo analysée ; audio reconnu ; données : sous-titres, télétexte, SCTE-35, événements HLS et DASH) ; **contrôles** (TR 101 290 ; conformité vidéo ; timing et buffers ; MP4/CMAF déclaré contre mesuré ; playlists, manifestes et alignement) ; **exploration** (structure, débits, syntaxe, image, rapport).

- [ ] Vérifier chaque ligne contre le code avant de l'écrire : rien n'y figure qui ne soit reconnu ou contrôlé ; « reconnu » et « analysé » ne sont pas confondus.
- [ ] Test : les quatre blocs sont présents, en français et en anglais, et l'écran tient sur 1366 × 768 sans défilement.
- [ ] Références visuelles refaites (acceptées a priori), images avant et après gardées.

### Task 13: relecture globale et clôture

- [ ] Relecture globale par le modèle le plus capable, depuis la base de la Tâche 0. Trois zones : noms, table, dossier et exécution (avec essai hostile du confinement) ; réécritures et ouverture ; moteur, contrat et interface. Puis un relecteur pour ce qui passe d'une zone à l'autre : adresse demandée contre adresse finale, toute sortie qui accuse le serveur d'un fait de la copie, identifiants dans les journaux, code mort de l'ancien rangement.
- [ ] Une vague de correction, relecture ciblée ; constats non corrigés dans `docs/05`.
- [ ] CI complète (`timeout 2700 xvfb-run -a cargo xtask ci`), puis porte de fuzz complète (`cargo xtask fuzz --jobs 6`), `cargo xtask trace` ; `COPY.*` et `NET.DL.*` à `implemented`.
- [ ] Bilan au porteur, avec une copie d'exemple à ouvrir dans l'application et dans un autre lecteur ; fusion locale dans `main` (autorisée par le porteur, CI verte et relecture close).

### Task 14: version 0.10.0

Fin de M8. Remplace la Tâche 19 du plan M8f, qui n'est pas exécutée séparément.

**Fichiers :** `docs/versions/0.10.0.md` ; fichiers de version (workspace, `app/package.json` et son verrou, configuration Tauri, `Cargo.lock`, `fuzz/Cargo.lock`) ; `README.md`, `docs/INSTALL.md`, `docs/05-feuille-de-route-mvp.md`, `deny.toml`.

- [ ] **Campagne complète** `timeout 7200 cargo xtask measure`, sur le code final : toutes les exigences `measure` de M8 et du MVP. Celle de la Tâche 17 de M8f ne suffit pas, M8f-bis et M8g ayant changé l'indexation et l'ouverture. `PERF.MP4.OPEN.01` au seuil de l'option B (indexation < 200 ms). Garde de charge seulement : ni fermeture d'applications demandée, ni reprise pour cause de charge. Seuil manqué : le chiffre au porteur, sans changer le seuil.
- [ ] `cargo deny check` vert (l'exception `RUSTSEC-2026-0724` a été levée pendant M8f-bis, `zbus` 5.19.2).
- [ ] Version 0.10.0 partout (`build: version 0.10.0`) ; `version_files_carry_the_workspace_version` vert.
- [ ] Notes à partir des brouillons et des « Reports » de M8b à M8g : formats, contrôles, conformité vidéo, timing et buffers, images perdues et export de diagnostic, copie à noms sûrs (**les copies faites avant s'ouvrent comme des manifestes ordinaires et ne sont pas reprises**), mesures, limites (direct et xlink en M14, audio en M9), défauts corrigés. Aucune donnée personnelle : relire les notes, les métadonnées des paquets et les captures.
- [ ] CI complète sur ce commit ; `packaging/ci/docker-trial.sh` pour 22.04, 24.04, 26.04 et Fedora 44, l'un après l'autre : les quatre paquets se construisent et `media-analyzer --version` donne `0.10.0`.
- [ ] Commit `docs(0.10.0): notes de version de M8, README, INSTALL`.
- [ ] Demander au porteur son accord explicite pour : fusion si elle n'est pas faite, étiquette `v0.10.0`, poussée de `main` et de l'étiquette, publication. **Rien de cela sans cet accord.**

## Auto-revue

- **Dépendances :** 0 → 1 → 2 → 3 ; 4 et 5 demandent 1 ; 6 demande 2 à 5 ; puis 7 → 8 → 9 → 10 → 11 → 12 → 13 → 14. La 4 et la 5 touchent toutes deux `copy/` : pas en parallèle.
- **Tâches les plus risquées :** la 6 (adresses `http(s)` lues dans des fichiers : tout endroit qui déduit « distant » du schéma doit demander au résolveur) et la 7 (retrait de l'ancien rangement et tri de ses tests).
- **Exigences :** `COPY.NAME.01` 1, 7, 11 · `COPY.TABLE.01` 2, 6, 7, 11 · `COPY.OPEN.01` 6, 10, 11 · `COPY.PLAY.01` 4, 5, 11 · `COPY.SAFE.01` 3, 7 · `COPY.RESUME.01` 8, 9 · `COPY.PATH.01` 7, 9, 10, 12.
- **Points « Réglé par M8g » :** lien posé pendant la copie 3 ; playlist déposée pendant l'écriture, `.old-N` 7 ; fichier à la place d'un dossier 3, 7 ; playlist et dossier homonymes 7 ; deux copies simultanées 3, 7 ; `.part` d'une playlist laissé par un arrêt brutal 8.
