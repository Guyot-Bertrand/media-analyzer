# M9-0a — navigation par la sélection dans l'arbre : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development, tâche par tâche : un agent neuf par tâche, une relecture par tâche, puis une relecture globale (Tâche 19). Les étapes se cochent (`- [ ]`).

**Objectif :** l'élément choisi dans l'arbre décide des onglets, du panneau Données, de la bande du bas et du filtre du rapport, sans qu'une vue ni un message d'aujourd'hui ne devienne introuvable.

**Architecture :** le moteur d'abord. Le rapport accepte un nœud de l'arbre comme filtre, résolu par la règle même qui compte les LED de l'arbre, et rend ce qui reste hors sélection dans la même lecture. L'index garde en mémoire bornée les sections PSI distinctes ; un décodeur pur en fait un arbre de champs. Les débits gagnent le débit annoncé et les pertes. L'interface ensuite : un module pur traduit « nœud + source » en niveau, onglets, bande et fil d'Ariane ; les vues nouvelles se construisent et se testent seules, puis la fenêtre bascule en une tâche sur la sélection.

**Pile :** Rust 2024, SQLite, React 19 + TS, Zustand, Fluent, Vitest, Playwright, WebdriverIO. **Aucune dépendance nouvelle** (`ma-bits` devient une dépendance ordinaire de `ma-ts`).

**Spec :** `docs/superpowers/specs/2026-12-30-m9-0a-navigation-design.md`. Exigences : `requirements/m9/navigation.yaml` (35). Maquettes : `docs/design/maquettes/` (`NavMatrice`, `Nav*`, `M9aReportFiltre`) ; `docs/design/HANDOFF.md`, « Navigation par la sélection dans l'arbre » : son tableau fait foi, complété par la spec là où il oublie une vue.

**Point de départ :** écrit le 2026-12-30 d'après `feat/m8g`, pas encore fusionnée. Aucun numéro de ligne n'est donné ; la Tâche 0 recale les noms.

## Contraintes globales

- Branche `feat/m9-0a`, tirée de `main` **après** la fusion de M8g. Ni version, ni étiquette, ni poussée ; fusion locale avec l'accord du porteur seulement.
- **Aucun message caché en silence** : tout filtre posé par la sélection est nommé, avec le nombre et la gravité la plus haute de ce qu'il écarte, même rapport replié.
- **Aucune vue ni action perdue** : l'inventaire de la Tâche 0 est la référence.
- **L'écran d'arrivée d'une vidéo est celui d'aujourd'hui.**
- **Jamais de vert sans jugement** : ni sur l'audio, ni sur une piste non analysée, ni sur une table absente. Ce qui manque au flux est dit absent, pas inventé.
- **Dire la vraie cause** et proposer l'action (bouton) quand quelque chose manque, échoue ou attend.
- **Le moteur n'émet aucun texte** : identifiants et `MsgDef`, textes dans `locales/{fr,en}/engine.ftl` ; interface dans `ui.ftl`. Français : U+00A0 avant « : », U+202F avant « ; ». `cargo xtask i18n check` vert.
- **Contrat seulement agrandi** (`contract_only_grows`) : champs optionnels, variantes et requêtes nouvelles ; régénération dans la même tâche (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, puis `cargo xtask mock record`).
- **Entrées hostiles** : aucune panique, boucle ni mémoire sans borne. `unsafe_code = "forbid"` hors de `ma-ffmpeg`.
- **Identité** : ni nom, ni machine, ni chemin réel dans le code, les tests, les documents, les messages de commit. Exemples sous `/home/demo`.
- **Garde de charge** : toute commande lourde passe par `systemd-run --user --scope -p CPUQuota=900% -p MemoryMax=18G -p MemorySwapMax=0 -p TasksMax=6000 nice -n 10 timeout <s> <commande>`. Les commandes ci-dessous sont écrites sans ce préfixe ; il est toujours dû.
- Tests en local, sans Internet, ciblés pendant les tâches ; CI complète à la Tâche 19 seulement. Tests d'interface sous `xvfb-run -a`. Deux thèmes, 1366 × 768. Disque : veille sous 50 Go.
- `#[covers("ID")]` ou `covers("ID")` sur chaque test d'exigence, à **chacun** des niveaux que l'exigence demande (`ui` : Vitest ou `app/tests/bridge` ; `e2e` : `app/tests/tauri`) ; seule la Tâche 19 passe une exigence à `implemented`. Titres de tests TS uniques par niveau.
- Commits par chemins explicites, terminés par `Co-Authored-By: <nom du modèle> <noreply@anthropic.com>` : chaque agent met le nom de son propre modèle.

## Points d'attention pour la revue

1. **PID partagé par deux programmes** : deux lignes dans l'arbre, une seule sélectionnée, le bon programme dans le fil d'Ariane (Tâche 11, `shared pid selects one row only`).
2. **L'arbre change sous la sélection** (PMT nouvelle pendant l'indexation, variante analysée, fragment qui reçoit son init) : la sélection reste si son nœud existe encore, sinon remonte à son parent, jamais à une fenêtre vide (Tâche 11, `selection survives a structure update`).
3. **Réponse en retard** : deux sélections rapides ; la page de rapport, la table ou les débits de la première n'écrasent pas ceux de la seconde (Tâches 8, 9 et 14, `late answer of the previous node is dropped`).
4. **Capture faite de PMT toutes différentes** (version qui tourne, ou flux hostile) : mémoire bornée, et la vue dit que la liste est coupée (Tâche 4, `section_log_is_bounded`).
5. **Filtre du rapport resté sur un élément après un « Aller à »** : fermer puis rouvrir un fichier, ou changer de variante analysée, ne garde pas l'ancien filtre (Tâche 14, `scope is reset with the session`).

## Choix de ce plan

Points laissés ouverts par les exigences :

- **N1 · PCR sur un PID dédié.** Sa ligne se choisit, au niveau « piste non découpée » : Piste (« ce PID ne porte que le PCR ») et Débits du PID ; filtre : son PID.
- **N2 · Repères de la barre de position : toujours ceux du fichier entier**, quel que soit le filtre. La barre est la vue d'ensemble ; les réduire cacherait des erreurs. Seul F8 suit le filtre. L'infobulle d'un repère dit l'élément concerné.
- **N3 · Clic sur une vignette de référence** (programme, variante) : change l'image courante, pas la sélection, comme un clic dans la barre. L'infobulle dit de choisir la vidéo pour la voir.
- **N4 · Pas de nœuds `ftyp` ni `mdat`.** L'arbre garde `moov`, segments d'initialisation et pistes ; les autres boîtes se voient dans Boîtes, depuis la racine.
- **N5 · Ctrl+Page↑ / Page↓ n'entre pas dans cette étape** : le changement de station vient avec les trames audio (M9-0b). Page↑ / Page↓ de Transport ne changent pas.

Choix de conception :

- **N6 · Deux nœuds dans l'interface** : `shown`, l'élément montré par la fenêtre, et `scope`, celui du filtre. Une sélection dans l'arbre ou le fil pose les deux ; « Aller à », F8 et les liens ne posent que `shown`.
- **N7 · Une seule règle de portée**, dans le moteur : les compteurs de l'arbre et le filtre appellent la même fonction. Un PID sans nœud (NIT, EIT) n'est visible qu'à la racine et compté hors sélection ailleurs.
- **N8 · « Hors sélection » ignore les autres filtres** : c'est tout ce que la sélection écarte du rapport, même si le filtre par type le cacherait aussi. Le total est donc vérifiable : sélection sans autre filtre + hors sélection = racine.
- **N9 · Propriétaire enregistré** pour les messages de manifeste et de MP4 seulement (colonne `owner`, chemin par préfixe). Ceux d'un TS ont déjà leur PID : l'indexation et TR 101 290 n'écrivent rien de plus.
- **N10 · Débit annoncé d'un manifeste** : il vaut pour la variante entière. Il n'est donc attribué à une piste que si la variante ou la Representation n'en contient qu'une ; sinon on passe au descripteur, puis au flux. Au niveau variante, c'est lui.
- **N11 · Table affichée** : table_id 0x00, 0x01, 0x02 et 0x42 (SDT actual). Une autre table sur le même PID (BAT, SDT other) est nommée et comptée, pas décodée.
- **N12 · Version courante** = la dernière dont toutes les sections au CRC juste ont `current_next_indicator` à 1. Une section au CRC faux ou « à venir » se consulte dans la liste, jamais comme courante.
- **N13 · Exports** : l'interface n'envoie jamais la portée à `export_report` ; le dialogue annonce le nombre de tout le rapport aux autres filtres près.
- **N14 · Garde de la CI** : elle ne porte aujourd'hui que sur le lot en cours. Hors livraison, elle vérifiera toute exigence `implemented`, quel que soit son lot, puisque cette étape modifie des tests du MVP et de M8. `current_lot` ne passe à M9 qu'une fois la 0.10.0 étiquetée : la garde de livraison de M8 en dépend.
- **N15 · Vues d'abord, bascule ensuite** : les Tâches 8 à 10 livrent des composants testés mais non branchés ; l'application reste celle d'aujourd'hui jusqu'à la Tâche 11.
- **N16 · Lien vers un message que le filtre écarte** (depuis une fiche, par exemple) : la portée passe à la racine, bandeau à l'appui, plutôt que de viser une ligne absente. Exception à `RPT.SCOPE.05`, **approuvée par le porteur** le 2026-12-30, avec l'approbation du plan (débit du manifeste réservé à la piste seule de sa variante, seuils de `PERF.NAV.01` confirmés). Aller à un message depuis le rapport ou par F8 garde toujours le filtre.

## Structure des fichiers

| Fichier | Rôle |
|---|---|
| `crates/ma-store/src/scope.rs` (nouveau) | `MessageScope` et sa traduction en SQL |
| `crates/ma-store/src/{schema,report,messages}.rs` | colonne `owner`, portée, compte hors sélection |
| `crates/ma-engine/src/scope.rs` (nouveau) | nœud de l'arbre → `MessageScope`, commun à l'arbre et au rapport |
| `crates/ma-ts/src/section_log.rs` (nouveau) | sections distinctes gardées, versions, bornes |
| `crates/ma-ts/src/section_syntax.rs` (nouveau) | section → arbre de champs ; pur |
| `crates/ma-engine/src/{tables.rs,api/tables.rs}` (nouveaux) | requête `table_view` |
| `crates/ma-engine/src/transport.rs`, `api/transport.rs` | débit annoncé, pertes |
| `fuzz/fuzz_targets/psi_syntax.rs` (nouveau) | décodeur de sections |
| `app/src/nav/levels.ts` (nouveau) | nœud + source → niveau, onglets, bande, fil ; pur |
| `app/src/nav/target.ts` (nouveau) | message ou vue demandée → nœud qui les porte ; pur |
| `app/src/components/{TableView,TracksView,TrackInfo,ClosedCard}/` (nouveaux) | vues Syntaxe d'une table, Pistes, Piste, non ouvert |
| `app/src/components/Breadcrumb/` (nouveau) | fil d'Ariane |
| `app/src/components/ReportTable/ScopeBanner.tsx` (nouveau) | bandeau du filtre |
| `app/tests/bridge/inventory.ts`, `inventory.spec.ts` (nouveaux) | inventaire d'avant l'étape, rejoué |

---

### Task 0: recalage, lot M9, inventaire et références

**Fichiers :** ce plan ; `xtask/src/{requirements,matrix,measure}.rs`, `requirements/m9/navigation.yaml`, `docs/05-feuille-de-route-mvp.md` ; créer `app/tests/bridge/inventory.ts` et `inventory.spec.ts`.

- [ ] **Étape 1 :** vérifier que M8g est fusionné et qu'aucun agent n'y travaille ; créer `feat/m9-0a` ; noter le commit de base (mesures, relecture globale).
- [ ] **Étape 2 :** vérifier chaque nom des blocs « Interfaces » et corriger le plan dans une section « Recalage », en fin de plan. Relever `SCHEMA_VERSION` (33 à l'écriture) et ses assertions, le nombre de cibles de fuzz (21), le prochain numéro de `docs/` (28 à l'écriture), les colonnes de `messages` et `message_counts`, et tout nouvel emploi de `selection`, `selectStream` et `tabsFor`.
- [ ] **Étape 3 :** lot M9. Test `m9_lot_is_between_m8_and_v1` : `Lot::M8 < Lot::M9 && Lot::M9 < Lot::V1`, et `lot: M9` se lit. Ajouter `Lot::M9` et son nom dans `matrix.rs` ; passer les 35 exigences de `V1` à `M9` et corriger la note de tête du fichier.
- [ ] **Étape 4 :** garde (N14). Test `implemented_requirement_of_another_lot_is_guarded` : hors livraison, une exigence MVP `implemented` sans test vert est une erreur, le lot courant étant M8 ; `release` reste limité au lot courant. Si la règle révèle des exigences déjà découvertes, les lister au porteur et restreindre la garde aux lots M8 et M9, sans changer de statut. `current_lot` : M9 si l'étiquette 0.10.0 existe, sinon inchangé, et le dire au « Recalage ».
- [ ] **Étape 5 :** inventaire de l'interface **d'aujourd'hui**, par une liste typée et un test qui la rejoue, vert avant tout changement :
```ts
export type Source = "ts" | "es" | "mp4" | "fmp4" | "fragment" | "hls" | "cmaf" | "dash";
export interface Entry { source: Source; kind: "view" | "menu" | "shortcut" | "tree-action" | "link";
  id: string; node: string | null /* nœud à choisir d'abord ; null : dès l'ouverture */; reached: (page: Page) => Promise<void> }
export const INVENTORY: readonly Entry[];
```
  Fichiers : `ts_ref`, `es_h264`, `mp4_h264_aac`, `fmp4_ref`, `frag_lone`, `hls_ts_ref`, `hls_cmaf`, `dash_template_number`. Sources de la liste : `tabsFor`, menus de `TitleBar`, `shortcuts.ts`, actions des lignes de l'arbre, appels de `showView`, `showBox`, `showSegments`, `openSheet`, `openSyntaxField`, `openTiming`, `showManifest`. Un compte par source est écrit en dur, pour qu'aucune entrée ne disparaisse en silence. Relever aussi ce que montrent Débits et Transport pour chaque source (base de `TS.BR.06`). Le test ne porte `covers("NAV.KEEP.01")` qu'à la Tâche 16.
- [ ] **Étape 6 :** références de mesure : garder sous `target/ref-m9-0a/` les binaires release `index_bench` et celui du banc TR 101 290, avec leur SHA-256 ; ne pas les purger avant la fin de l'étape.
- [ ] **Étape 7 :** placer M9-0a et M9-0b dans `docs/05`. Commits `docs(m9-0a): plan recalé`, `feat(xtask): lot M9, garde de toute exigence implémentée`, `test(m9-0a): inventaire des vues et actions`.

### Task 1: portée d'un message dans un TS (moteur et base)

**Fichiers :** créer `crates/ma-store/src/scope.rs`, `crates/ma-engine/src/scope.rs` ; modifier `crates/ma-store/src/report.rs`, `crates/ma-engine/src/{report,structure}.rs`, `api/report.rs`, contrat. Tests : dans ces modules et `crates/ma-engine/tests/report.rs`. Couvre `RPT.SCOPE.03`, part `unit` de `RPT.SCOPE.01` et `RPT.SCOPE.02`.

**Interfaces, produit :**
```rust
// ma-store
pub enum MessageScope {
    Pid(u16),
    Program { program: u16, pids: Vec<u16> /* triés, sans doublon : pistes, PMT, PCR */ },
    Nothing, // nœud connu, qui ne peut porter aucun message
}
// MessageFilter gagne `pub scope: Option<MessageScope>` ; None : racine
pub struct Outside { pub errors: u64, pub warnings: u64, pub infos: u64, pub muted: u64 }
// ma-engine
pub(crate) fn scope_of(s: &Structure, node: &NodeId) -> Result<Option<MessageScope>, ApiError>; // racine : Ok(None)
// contrat
// ReportFilter.node?: NodeId            ReportCounts.outside?: ReportOutside  (absent sans `node`)
```

- `pid:<n>` est accepté même sans nœud dans l'arbre (ligne PCR, N1). Un autre nœud inconnu : `ApiError` d'argument invalide, jamais « tout ».
- Portée d'un programme : `program == N` **ou** PID parmi les membres ; exactement la règle de `pid_tally`, à remplacer par l'appel commun.
- `outside` se lit dans la **même transaction** que les compteurs, sans les autres filtres (N8).
- Pages : la portée passe par l'index `messages_pid` ; quand elle n'exclut aucune clé de `message_counts`, retirer le critère, pour garder le saut par `message_marks`.

- [ ] **Étape 1 :** tests, vus échouer :
  - `scope_of_programs_tracks_and_tables` : `tr_cc`, 14 messages à la racine ; `pid:256` : 1 erreur 1.4, au paquet 31 922 ; `pid:257` : 5 ; `prog:1` : 6 ; `prog:2` : 0.
  - `scope_of_tables` : `tr_crc`, `pat` a l'erreur 2.2 du PID 0x0000 (paquet 5 565) et pas celle de 0x0011 ; `pid:4096`, celle du paquet 10 864.
  - `shared_pid_counts_for_each_program` et `dedicated_pcr_belongs_to_its_program` : TS construits.
  - `selection_plus_outside_is_the_total` (proptest) : messages, portées et filtres tirés au hasard, écriture en cours ; pour toute portée, compteurs sans autre filtre + `outside` = compteurs de la racine.
  - `tree_counts_equal_the_scoped_report` : pour chaque nœud de `ts_ref`, `tr_cc`, `tr_crc`, `mpts_3prog`, compteurs du nœud = `report_counts { node }`.
  - `page_groups_and_counts_share_the_scope` : les trois requêtes, `End` et `After` compris.
- [ ] **Étape 2 :** implémenter ; tests verts ; régénérer le contrat et les enregistrements.
- [ ] **Étape 3 :** porte de performance, avant d'aller plus loin : `flood_scope_is_fast`, à côté de `five_million_messages_page_fast` et dans le même groupe sériel : 5 millions de messages, portée d'un PID qui en a 90 % puis d'un PID qui en a 0,1 % : compteurs + hors sélection + première page + dernière page < 1 s. Seuil manqué : essayer un index `(pid, program)`, puis des marques par portée calculées à la demande ; ne pas baisser le seuil.
- [ ] **Étape 4 :** commit `feat(rapport): filtrer par un nœud de l'arbre et compter le reste`.

### Task 2: portée d'une variante, d'une Period et d'une boîte

**Fichiers :** `crates/ma-store/src/{schema,scope,report,messages}.rs`, `crates/ma-engine/src/{scope,manifest_state,ott,ott_dash,bmff}.rs`, `crates/ma-open/src/bmff/report.rs`. Tests : `crates/ma-engine/tests/{ott_api,dash_api,bmff_report}.rs`. Couvre `RPT.SCOPE.04`.

**Interfaces, produit :**
```rust
// colonne `owner TEXT NOT NULL DEFAULT ''` de `messages` et de `message_counts` (dans sa clé) ; SCHEMA_VERSION + 1
// valeurs : "v<n>" variante HLS, "r<n>" rendu, "p<p>", "p<p>/a<a>", "p<p>/a<a>/r<r>", "p<p>/e<e>" (DASH),
//           "moov", "moov/<boîte>…", "i<k>/…" (segment d'initialisation), "" sinon
MessageScope::Owned { prefix: String, media: bool, tracks: bool }
MessageScope::Track(u32)
```

- Préfixe : `owner = P OR (owner >= P || '/' AND owner < P || '0')` ; ainsi `p1` ne prend pas `p10`. Index partiel sur `owner <> ''`.
- `media` : vrai pour la variante ou la Representation analysée et pour ce qui la contient (Period, AdaptationSet) ; ajoute tous les messages qui ne viennent pas du contrôle du manifeste. `tracks` : ajoute les messages de piste (`moov`, init analysé).
- Un message de manifeste sans variante désignée garde `owner` vide : racine seulement. Une playlist commune à plusieurs variantes : le message est compté pour celle que ses paramètres désignent.
- Dans une variante TS analysée, `prog:`, `pid:` et tables suivent la Tâche 1.

- [ ] **Étape 1 :** tests, vus échouer : `variant_scope_excludes_the_other_variant` (`hls_ts_faults`, les deux variantes, plus la réunion et le reste = total) ; `period_scope` (`dash_multiperiod` et un MPD construit de 11 Period fautives : `period:1` sans les messages de `period:10`) ; `adaptation_set_contains_its_representations` ; `moov_contains_its_tracks_messages`, `track_scope_is_its_own` (MP4 fautif du corpus) ; `cmaf_init_scope` ; `total_is_kept_for_every_node` sur chaque nœud de ces fichiers ; `ts_messages_have_no_owner`.
- [ ] **Étape 2 :** implémenter, y compris la recopie des messages de manifeste dans la base de la session ; mettre à jour les assertions de `SCHEMA_VERSION`.
- [ ] **Étape 3 :** `cargo nextest run -p ma-store -p ma-open -p ma-engine` ; commit `feat(rapport): portée des variantes, des Period et des boîtes`.

### Task 3: ligne PMT dans l'arbre du moteur

**Fichiers :** `crates/ma-engine/src/{structure,scope}.rs`, `api/structure.rs`, contrat, enregistrements ; `app/src/components/StructureTree/` (libellé et LED de la ligne, sans sélection). Couvre la part `unit` de `PSI.TREE.01`.

**Interfaces, produit :** `NodeKind::Pmt { program: u16, pid: u16 }`, nœud `pmt:<program>`, premier enfant du programme ; `scope_of("pmt:<n>")` = `MessageScope::Pid(pmt_pid)`.

- [ ] **Étape 1 :** tests : `each_program_has_its_pmt_row` (`mpts_3prog`, 3 lignes, PID de la PAT) ; `pmt_row_counts_its_pid` (`tr_crc`, 0x1000) ; `announced_program_without_pmt_keeps_its_row` (TS construit) ; `two_programs_on_one_pmt_pid` (deux lignes, mêmes compteurs). Côté interface : la ligne s'affiche et n'est pas comptée comme une piste.
- [ ] **Étape 2 :** implémenter ; réécrire le critère de `STRUCT.TREE.01` (nœuds exacts de `ts_ref`, une ligne PMT de plus) et ses tests, avec un commentaire daté qui garde l'ancien critère ; revoir les exports de la structure.
- [ ] **Étape 3 :** commit `feat(structure): une ligne PMT sous chaque programme`.

### Task 4: sections gardées par l'index

**Fichiers :** créer `crates/ma-ts/src/section_log.rs` ; modifier `psi.rs`, `structure.rs`, `index.rs`, `lib.rs`. Sert `PSI.VIEW.02`, `PSI.VIEW.03`, `PSI.ROBUST.01`.

**Interfaces, produit :**
```rust
pub struct KeptSection { pub pid: u16, pub bytes: Vec<u8> /* en-tête et CRC compris */, pub complete: bool,
    pub first_packet: u64, pub first_offset: u64, pub seen: u64 }
pub struct SectionLog { /* … */ }
impl SectionLog {
    pub fn push(&mut self, pid: u16, bytes: &[u8], complete: bool, packet: u64, offset: u64);
    pub fn of_pid(&self, pid: u16) -> &[KeptSection];   // ordre de première apparition
    pub fn dropped(&self, pid: u16) -> u64;             // sections distinctes non gardées
}
pub const MAX_SECTIONS_PER_PID: usize = 1_024;
pub const MAX_LOG_BYTES: usize = 8 << 20;
// TsIndex::section_log(&self) -> &SectionLog
```

- Entrent : tout ce que reçoivent les PID de PAT, CAT, SDT et des PMT annoncées, CRC faux, `current_next_indicator` à 0 et section coupée (`complete: false`) compris. La règle d'application des tables ne change pas.
- Voie rapide : mêmes octets que la dernière section du même `(table_id, extension, section_number)` : un compteur, aucune allocation. C'est le cas de presque toutes les sections.

- [ ] **Étape 1 :** tests : `identical_sections_are_counted_once` ; `pmt_changed_twice_keeps_three_versions` (TS construit, première position de chacune) ; `bad_crc_is_kept_and_not_applied` (`tr_crc`, PID 0x1000, paquet 10 864) ; `truncated_section_is_kept_incomplete` ; `section_log_is_bounded` (100 000 PMT toutes différentes : bornes tenues, `dropped` exact) ; `structure_is_unchanged` (`corpus_structure` et `index_guard` verts sans toucher leurs empreintes).
- [ ] **Étape 2 :** implémenter ; mesurer aussitôt `index_bench` sur `mpts_long` contre la référence de la Tâche 0, 6 tours alternés ; au-delà de 1,02, corriger avant de poursuivre.
- [ ] **Étape 3 :** commit `feat(ts): sections PSI distinctes gardées par l'index`.

### Task 5: décodage d'une section et requête `table_view`

**Fichiers :** créer `crates/ma-ts/src/section_syntax.rs`, `crates/ma-engine/src/{tables.rs,api/tables.rs}`, `fuzz/fuzz_targets/psi_syntax.rs` ; modifier `api/{methods,ts}.rs`, `crates/ma-testkit/src/oracle.rs`, `xtask/src/fuzz.rs`, `examples/record_mock.rs`, contrat, `locales/*/engine.ftl`. Couvre les parts `unit` de `PSI.VIEW.01` à `03` et de `PSI.ROBUST.01`.

**Interfaces, produit :**
```rust
// ma-ts : arbre de `ma-bits`, positions en bits depuis le début de la section
pub fn section_syntax(bytes: &[u8]) -> SectionSyntax;
pub struct SectionSyntax { pub root: SyntaxNode, pub stopped_at_bit: Option<u64>, pub crc: Option<(u32 /* lu */, u32 /* calculé */)> }
// contrat : table_view(session, table, section?) -> Reply<TableView>
pub enum TableRef { Pat, Cat, Sdt, Pmt { program: u16 } }
pub struct TableView { pub pid: Option<u16>, pub sections: Vec<TableSection>, pub current: Option<u32>, pub missing: Vec<u8>,
    pub other_tables: Vec<OtherTable>, pub dropped: u64, pub shown: Option<SectionView> }
pub struct TableSection { pub key: u32, pub version: Option<u8>, pub number: Option<u8>, pub last_number: Option<u8>,
    pub state: SectionState /* Current | Past | Next | BadCrc | Truncated */, pub first_packet: u64, pub first_offset: u64, pub seen: u64 }
pub struct SectionView { pub key: u32, pub tree: SyntaxNodeView, pub bytes: BoxBytes,
    pub crc_read: Option<u32>, pub crc_computed: Option<u32>, pub stopped_at_bit: Option<u64> }
```
`key` est le rang dans `SectionLog::of_pid`, donc stable pendant l'indexation. `current` et `missing` suivent N12. `section` absent : la courante, sinon la première.

- Descripteurs décodés : `registration` (0x05), `CA` (0x09), `ISO_639_language` (0x0A), `maximum_bitrate` (0x0E), `service` (0x48), `stream_identifier` (0x52), `teletext` (0x56), `subtitling` (0x59), AC-3 (0x6A), E-AC-3 (0x7A), AAC (0x7C). Tout autre : étiquette, longueur, octets.
- Oracle : `tsduck_tables(path, pid) -> Vec<Value>` sur `tstables --log-json-line`, comparé champ à champ, sans que le code du produit serve à fabriquer l'attendu.

- [ ] **Étape 1 :** tests : `tables_match_tsduck` (`ts_ref` : PAT, PMT, SDT ; `ts_tr` : CAT ; descripteurs compris) ; `unknown_descriptor_is_tag_length_bytes` ; `every_leaf_covers_its_bits` (feuilles contiguës, sans trou ni recouvrement, CRC compris) ; `crc_values` (`ts_ref` : PAT égale ; `tr_crc` : PMT différente, état `BadCrc`, `current` désigne une autre section) ; `three_versions_then_pick_one` ; `sdt_in_two_sections` et `missing_section_is_said` (`missing == [1]`) ; `pmt_never_received` (aucune section, `pid` présent) ; `cat_absent` (`pid: None`).
- [ ] **Étape 2 :** robustesse : `corrupt_lengths_stop_where_read` (section_length, program_info_length, ES_info_length, descriptor_length faux, un par un) : champs lus, `stopped_at_bit` exact ; proptest d'octets quelconques sans panique. Cible de fuzz `psi_syntax`, amorces tirées de `ts_ref`, 10 minutes ; compte des cibles de `xtask` mis à jour.
- [ ] **Étape 3 :** implémenter, régénérer contrat et enregistrements (`ts_ref` : les trois tables) ; commit `feat(moteur): lire les tables PSI, versions et CRC compris`.

### Task 6: débit annoncé, pertes et export des débits

**Fichiers :** `crates/ma-engine/src/transport.rs`, `api/{transport,methods,export}.rs`, `export/views.rs`, contrat. Tests : `crates/ma-engine/tests/{transport,export,ott_api}.rs`. Couvre les parts `unit` de `TS.BR.03` à `05` et de `RPT.SCOPE.06`.

**Interfaces, produit :**
```rust
pub enum RateSource { Manifest, Descriptor, Stream }
pub struct NominalRate { pub bps: u64, pub source: RateSource }
// PidRateView.nominal?: NominalRate
// track_losses(session, pids) -> Reply<TrackLosses>
pub struct TrackLosses { pub total: u64, pub marks: Vec<LossMark> /* 2 000 au plus */, pub grouped: bool }
pub struct LossMark { pub pid: u16, pub slice: i64 /* même axe que SeriesPointView::slice_from */, pub packet: u64, pub count: u32 }
// ExportedView::Bitrates gagne `pids?: Vec<u16>` (vide : tous)
```

- Descripteur : `maximum_bitrate_descriptor` (0x0E), unité de 50 octets/s. Flux : HRD H.264/HEVC, `bit_rate` MPEG-2, débit d'en-tête audio s'il est déjà lu par l'index ; sinon aucune annonce. Manifeste : N10.
- Pertes : messages 1.4 du PID, à l'instant d'arrivée du paquet ; au-delà de 2 000, regroupées par tranche, `total` restant exact.

- [ ] **Étape 1 :** tests : `nominal_rate_sources` (trois cas construits, puis deux sources présentes : la première de l'ordre ; aucune : `None`) ; `manifest_rate_only_for_a_single_track` ; `losses_of_tr_cc` (0x0101 : 5 ; 0x0201 : 0 ; tranche égale à celle du paquet) ; `flood_of_losses_is_grouped` ; `program_series_sum` (`mpts_3prog`, programme 1 : somme des séries = total à chaque point, aucun PID étranger) ; `single_pid_equals_its_root_row` (`ts_cbr25`, 0x0100) ; `bitrate_export_of_one_pid` ; `report_export_ignores_nothing_silently` : `export_report` sans `node` est octet pour octet le même quelle que soit la dernière requête ; `diagnostic_has_no_scope`.
- [ ] **Étape 2 :** implémenter ; contrat et enregistrements ; commit `feat(débits): débit annoncé et sa source, pertes, export par piste`.

### Task 7: le tableau des niveaux, module pur

**Fichiers :** créer `app/src/nav/{levels,target}.ts` et leurs tests. `Tabs/tabs.ts` garde `TabSpec` ; `tabsFor` reste en service jusqu'à la Tâche 11. Couvre la part `unit` de `NAV.SEL.04`.

**Interfaces, produit :**
```ts
export type Level = "root" | "program" | "video" | "audio" | "table" | "uncut" | "data" | "closed" | "box";
export type SourceKind = "ts" | "es" | "mp4" | "fmp4" | "fragment" | "hls" | "cmaf" | "dash";
export type Band = "strip" | "ref" | "bar";
export interface NodeRef { row: string /* id unique de ligne, parent compris */; node: string /* id du moteur */ }
export interface NavContext { source: SourceKind; root: TreeNode; analyzed: string | null }
export function levelOf(ctx: NavContext, ref: NodeRef): Level;
export function tabsOf(ctx: NavContext, ref: NodeRef): TabSpec[];
export function bandOf(ctx: NavContext, ref: NodeRef): { band: Band; video: number | null };
export function crumbsOf(ctx: NavContext, ref: NodeRef): NodeRef[];               // de la racine au nœud
export function defaultRef(ctx: NavContext): NodeRef;                             // NAV.SEL.02
export function keepTab(from: Level, to: Level, tab: string, tabs: TabSpec[]): string;
export function survivor(ctx: NavContext, ref: NodeRef): NodeRef;                 // nœud disparu : son parent
// target.ts
export function refOfMessage(ctx: NavContext, row: ReportRow, near: NodeRef): NodeRef | null;
export function refOfView(ctx: NavContext, view: string, near: NodeRef): NodeRef | null;
```

| Niveau | TS | MP4 | fMP4 local | Fragment | HLS, CMAF, DASH |
|---|---|---|---|---|---|
| root | transport, bitrate | transport, bitrate, boxes | transport, bitrate, segments, boxes | boxes | variants, manifest |
| program | tracks, bitrate | — | — | — | analysé : tracks, bitrate, segments, manifest, transport |
| video | video, syntax, bitrate, timing | idem | idem | video, syntax | video, syntax, bitrate, timing |
| audio | info, bitrate | idem | idem | idem | idem |
| table | syntax | — | — | — | syntax |
| uncut, data | info ; bitrate s'il y a un PID | info | info | info | info ; bitrate s'il y a un PID |
| closed | — | — | — | — | info |
| box | — | boxes | boxes | boxes | boxes |

ES brut : la piste a les onglets de l'inventaire. Representation dont seule la table des segments se lit (`tableOnly`) : segments, manifest. Period et AdaptationSet sans rien d'analysé : closed. Programme d'une variante TS : comme un TS.

- `refOfMessage` : PID → sa piste, dans le programme de `near` d'abord ; PID de table → la table ; piste MP4 → la piste ; `owner` ou manifeste → l'élément désigné ; boîte → `moov` ou l'init ; sinon `null` (la fenêtre ne change pas).
- `refOfView` : transport → racine du TS ou variante ; segments → variante, ou racine d'un fMP4 ; manifest et variants → racine ; boxes → racine ou init ; video, syntax, timing → la vidéo courante ; `near` s'il porte déjà la vue.

- [ ] **Étape 1 :** `levels.test.ts` : un test par ligne du tableau et par source, sur les arbres enregistrés du mock et des arbres construits, valeurs en dur ; `every node of every recording has at least one tab` ; `every former tab has a bearer` (chaque vue de l'inventaire a un nœud selon `refOfView`) ; `keepTab` : Syntaxe gardée de 0x0100 à 0x0110 ; vidéo sur Débits → programme : Pistes ; programme → vidéo : Vidéo ; `defaultRef` : vidéo, racine sans vidéo, racine d'un manifeste non analysé ; `survivor`.
- [ ] **Étape 2 :** implémenter ; commit `feat(nav): niveaux, onglets et bande d'après le nœud`.

### Task 8: vue Syntaxe d'une table

**Fichiers :** créer `app/src/components/TableView/` ; réutiliser `SyntaxPane` et `HexView` ; `locales/*/ui.ftl`. Maquettes : `NavTS_pat`, `NavTS_sdt`. Couvre les parts `ui` de `PSI.VIEW.01` à `03`, `PSI.ROBUST.01`.

**Interfaces, produit :** `<TableView session table: TableRef />` ; `tableInfo(view: TableView): InfoRow[]` pour le panneau Données (PID, version, sections).

- [ ] **Étape 1 :** tests Vitest sur le mock : volets section et boucle ; choisir un champ surligne ses octets, et l'inverse ; pas de fiche ; « CRC_32 vérifié » sur `ts_ref` ; CRC faux : LED d'erreur, valeur lue et valeur calculée, jamais dite courante ; liste des versions avec leur position, en choisir une l'affiche ; section manquante dite ; liste coupée dite ; arrêt de lecture situé ; PMT jamais reçue : « aucune section reçue », sans vert ; autre table du PID nommée ; clavier ; `late answer of the previous node is dropped`.
- [ ] **Étape 2 :** implémenter ; textes fr et en ; commit `feat(ui): syntaxe des tables PSI`.

### Task 9: Débits d'une piste et d'un programme

**Fichiers :** `app/src/components/BitrateView/` ; créer `BitrateView/nominal.ts`, `losses.ts`. Maquettes : `NavTV_v_debit`, `NavTV_a1_debit`. Couvre les parts `ui` de `TS.BR.03` à `06`.

**Interfaces, produit :** `BitrateView` gagne `scope: { kind: "all" } | { kind: "program"; program: number; pids: number[] } | { kind: "track"; pid: number }`, par défaut `all` : le rendu d'aujourd'hui, à l'identique.

- [ ] **Étape 1 :** tests : piste : une série, mêmes minimum, moyenne, maximum et part que la ligne de la racine (`ts_cbr25`) ; tireté « annoncé » avec sa source, ou « moyen » sans le mot « annoncé » ; pertes de 0x0101 de `tr_cc` : 5 marques, forme et texte en plus de la couleur, lisibles au clavier ; 0x0201 : aucune ; piste sans paquet : phrase et raison ; pertes pas encore analysées : « en attente de TR 101 290 », pas « aucune perte ». Programme : total = somme affichée, part dite « du programme » ou « du multiplex ». Clic : image courante changée, sélection non. Conteneur sans analyse de débit : « sans objet » et la raison, d'après le relevé de la Tâche 0. `late answer of the previous node is dropped`.
- [ ] **Étape 2 :** implémenter ; commit `feat(ui): débits d'une piste et d'un programme`.

### Task 10: vues Pistes, Piste et carte « non ouvert »

**Fichiers :** créer `app/src/components/{TracksView,TrackInfo,ClosedCard}/`. Maquettes : `NavTS_prog`, `NavTV_prog`, `NavTV_a4`, `NavTS_sub`, `NavHLS_v720`, `NavHLS_afra`, `NavDASH_ev0`. Couvre `NAV.TRACKS.01`, `NAV.LEVEL.08` et la part composants de `NAV.LEVEL.06`, `NAV.LEVEL.07`.

**Interfaces, produit :** `<TracksView ctx node onSelect(ref) />` ; `<TrackInfo ctx node onShowBitrate? />` ; `<ClosedCard ctx node />`, qui appelle les mêmes actions que la ligne de l'arbre (`requestVariant`, `cancelWait`) ; `whyUncut(node): { reasonId: string; stepId: string | null }`.

- [ ] **Étape 1 :** tests Pistes : une ligne par piste, axe commun ; `tr_cc` programme 1 : pertes de 0x0101 marquées et comptées (5) ; piste non découpée hachurée avec sa raison ; débit non analysé : raison ; choisir une ligne sélectionne la piste ; série lue en **une** requête `bitrate_series` pour tout le programme.
- [ ] **Étape 2 :** tests Piste : audio : PID, descripteur, langue, « trames : étape suivante » ; AC-4 0x0105 de `ts_unsupported` et sous-titres 0x0103 de `ts_ref` : raison, étape prévue, bouton vers Débits ; PCR seul (N1) ; EventStream et texte : sans bouton Débits ; langue ou descripteur manquants dits absents ; `no green led on unjudged tracks`.
- [ ] **Étape 3 :** tests carte : variante non analysée : « Analyser cette variante », même effet que la ligne de l'arbre ; injoignable : code HTTP ou cause réseau, et « Réessayer » ; en attente : progression et annulation ; rendu audio séparé : « un seul média à la fois », « Ouvrir » ; l'afficher n'envoie aucune requête d'ouverture.
- [ ] **Étape 4 :** implémenter ; commit `feat(ui): vues Pistes, Piste et élément non ouvert`.

### Task 11: bascule de la fenêtre sur la sélection

**Fichiers :** `app/src/store/{app,goto}.ts`, `StructureTree/*`, `AppShell/*`, `Tabs/*`, `StreamHead.tsx` ; créer `components/Breadcrumb/`. Ont `selection` pour source et sont à revoir : `SegmentsView`, `TimingView`, `SyntaxView`, `TransportView`, `BoxDetail`, `VideoSheet`, `CheckNotice`, `useTabLeds`, `seeInTiming`. Couvre `NAV.SEL.02` à `04`, `NAV.LEVEL.01` à `07`, `NAV.LEVEL.09`, part `ui` de `PSI.TREE.01` et `NAV.SEL.01`.

**Interfaces, produit (store) :**
```ts
nav: { shown: NodeRef; scope: NodeRef } | null;
select(ref: NodeRef): void;                    // arbre, rail, fil : pose shown et scope
reveal(ref: NodeRef, view?: string): void;     // message, F8, lien : pose shown seulement
selection: { video: number | null; pid: number | null };   // dérivé de `shown` ; seuls select et reveal l'écrivent
```
`selectStream` disparaît. `goToFrame` ne change plus la sélection. `current` garde la dernière vidéo et son image ; choisir une autre vidéo envoie `select_video` et va à son image 0, comme aujourd'hui ; revenir à la même garde l'image.

- [ ] **Étape 1 :** tests du store : `reveal keeps the scope` ; `selection survives a structure update` ; `closing resets the selection` ; image 40 → racine → vidéo : image 40.
- [ ] **Étape 2 :** arbre et rail : toute ligne se choisit, clic et clavier ; une seule est `aria-selected` ; `shared pid selects one row only` ; les actions des lignes restent et ne sélectionnent pas ; le rail offre les mêmes nœuds.
- [ ] **Étape 3 :** fil d'Ariane : fichier, programme, piste sur `ts_ref` ; boutons au clavier, infobulle « Remonter à ce niveau » ; dernier segment `aria-current` ; à 1366 × 768 aucun défilement horizontal, libellé coupé entier dans l'infobulle. Codec, profil, définition, cadence et débit de `StreamHead` restent lisibles sur une piste vidéo.
- [ ] **Étape 4 :** fenêtre : onglets de `tabsOf`, `TableView`, `TracksView`, `TrackInfo`, `ClosedCard` branchées, `BitrateView` avec sa portée ; Boîtes s'ouvre sur `moov` ou l'init choisi ; Transport d'une variante garde le bandeau du segment courant. Tests de pont `navigation-levels.spec.ts` : un par exigence `NAV.LEVEL`, sur les fichiers cités par ses critères. `default screen is unchanged` : `ts_ref`, `mp4_h264_aac`, `es_h264` s'ouvrent sur Vidéo, image 0, vignettes ; manifeste sur Variantes ; MP4 audio seul sur Transport.
- [ ] **Étape 5 :** supprimer `tabsFor` et ses règles ; réécrire, avec commentaire daté gardant l'ancien critère, `UI.TABS.01` (« piste audio : Piste et Débits »), `UI.SEG.TAB.01` (« Variantes et Manifeste à la racine ; Segments sur la variante analysée ») et `UI.SEG.TRANSPORT.01` (« Transport de la variante analysée »), puis leurs tests. Aucun test supprimé sans remplaçant nommé au rapport.
- [ ] **Étape 6 :** e2e `app/tests/tauri/navigation.e2e.ts` : `NAV.SEL.01`, `NAV.SEL.02` sur la vraie application. Commits par sujet (`feat(nav): …`).

### Task 12: bande du bas et raccourcis d'image

**Fichiers :** `ThumbnailBar/*`, `PositionBar/*`, `AppShell/layout.ts`. Couvre `NAV.BAND.01`, `NAV.SEL.05`.

- [ ] **Étape 1 :** tests de pont : programme 2 de `mpts_3prog` : vignettes numérotées à partir de 1000, « piste de référence » ; clic sur l'une : image courante changée, sélection non (N3) ; programme 2 de `tr_cc` : barre seule ; racine de `tr_cc` : repères gardés, hachures pendant l'indexation ; repères identiques sur 0x0100 et sur la racine (N2) ; barre seule de 44 px, hauteur rendue à la vue ; clic dans la barre sans changement de sélection.
- [ ] **Étape 2 :** ←, →, Ctrl+←, Ctrl+→, Début, Fin, Ctrl+G sans effet sur programme, table et audio, et leurs boutons absents ou inactifs avec la raison ; actifs sur la vidéo ; Ctrl+I intact sur un fragment ; Page↑ / Page↓ intacts dans Transport. Réécrire `NAV.KEY.01` : « une piste vidéo étant sélectionnée ».
- [ ] **Étape 3 :** la vidéo de référence demande `select_video` si elle n'est pas la vidéo courante, sans toucher au cache d'images de celle-ci tant qu'aucune vignette n'est demandée. Commit `feat(ui): bande du bas selon le niveau`.

### Task 13: panneau Données par niveau

**Fichiers :** `DataPanel/*` ; créer `DataPanel/levelInfo.ts`. Couvre les critères « panneau Données » de `NAV.LEVEL.01` à `09`, et `NAV.SEL.01`.

**Interfaces, produit :** `levelInfo(ctx, ref, sources): InfoGroup[]`, pur ; `InfoRow { labelId; value: string | null; absentId? }` (valeur manquante : « absent du flux », ou « pas encore lu » pendant l'indexation, jamais confondus).

- [ ] **Étape 1 :** tests, valeurs en dur : racine TS (nom, format, taille, durée, programmes, pistes, débit total) ; manifeste (adresse, type, variantes, rendus, et pour un MPD Period et profil) ; MP4 (nom, marque, taille, durée, pistes) ; programme (service, PMT, porteur du PCR, pistes) ; variante (débit annoncé, codecs, conteneur, segments par origine) ; Period et AdaptationSet limités à leur contenu ; table (`tableInfo`) ; piste non découpée ; `moov` (type, offset, taille). Vidéo : panneau d'aujourd'hui, groupe des pistes alignées compris.
- [ ] **Étape 2 :** test de pont `four parts of one level` : sur `ts_ref`, racine, PAT, programme, 0x0100, 0x0101 : onglets, Données, bande et bandeau du rapport du même niveau (le bandeau est ajouté au test en Tâche 14). Adresses avec identifiants masquées comme aujourd'hui.
- [ ] **Étape 3 :** implémenter ; commit `feat(ui): panneau Données selon le niveau`.

### Task 14: rapport filtré par la sélection

**Fichiers :** `ReportTable/{ReportTable,CheckNotice}.tsx`, `reveal.ts`, `useReveal.ts` ; créer `ScopeBanner.tsx` ; `ExportDialog`. Maquette : `M9aReportFiltre`. Couvre `RPT.SCOPE.01`, `02`, `05` et `06` (`ui`, `e2e`).

- `filter.node` = `scope.node`, absent à la racine ; les autres filtres sont gardés quand la portée change.
- Un « Aller à » vers un message que la portée écarte (lien d'une fiche, par exemple) : `reveal` montre l'élément, et N16 s'applique. C'est le seul cas où un lien touche la portée ; test `a link to a filtered out message finds its row`.

- [ ] **Étape 1 :** tests : 0x0100 de `tr_cc` : 1 erreur 1.4, bandeau au nom de la piste, « 5 erreurs hors sélection » parmi son compte, LED d'erreur ; 0x0101 : 5 ; « Tout afficher » : racine choisie, 14 messages, bandeau disparu ; filtres par type et recherche gardés et cumulés ; rapport replié : nombre et LED visibles ; pendant une analyse, liste et hors sélection viennent de la même réponse ; `tr-format-unsupported` de `tts_h264` à la racine seulement ; `scope is reset with the session` ; `late answer of the previous node is dropped`.
- [ ] **Étape 2 :** `RPT.SCOPE.05` : programme 1 choisi, aller à une 1.4 de 0x0101 : fenêtre et fil sur 0x0101, rapport et bandeau sur le programme 1 ; choisir ensuite dans l'arbre ou le fil remet la portée. En pont et dans `app/tests/tauri/report.e2e.ts`, avec `RPT.SCOPE.01`.
- [ ] **Étape 3 :** `RPT.SCOPE.06` : CSV exporté depuis 0x0100 = celui de la racine, à l'octet ; le dialogue annonce 14 et dit « hors sélection compris » ; même diagnostic ; export de Débits d'une piste : ce PID seul ; export de Pistes : débits des PID du programme.
- [ ] **Étape 4 :** implémenter ; commit `feat(rapport): filtre de la sélection et messages hors sélection`.

### Task 15: erreur suivante dans la sélection

**Fichiers :** `ThumbnailBar/{issues.ts,ThumbnailBar.tsx}`, `AppShell.tsx` (commandes hors d'une vidéo). Couvre `NAV.ISSUE.01`, `NAV.ISSUE.02`.

**Interfaces, produit :**
```ts
export interface IssueCursor { seq: number | null; offset: number | null }   // dernier message visé, sinon position de l'image courante
export function nextIssueInFile(rows: readonly ReportRow[], from: IssueCursor, dir: 1 | -1): ReportRow | null;
```
Ordre : `offset`, puis `seq` ; les messages sans position viennent après tous les autres, par `seq`. Le curseur `seq` tombe dès que l'image courante change autrement que par F8. Deux lectures : le fichier entier pour les repères, la portée pour F8 (une seule à la racine). La portée est `nav.scope`, pas l'élément montré.

- [ ] **Étape 1 :** tests : 0x0100 de `tr_cc`, image 0 : F8 → paquet 31 922, puis plus rien ; racine : tous les PID, ordre du fichier, aller puis retour symétriques, rapport complet, fenêtre sur l'élément du message ; plusieurs messages au même octet : chacun visité une fois ; sans image mais avec position : ligne choisie et visible, barre placée, image inchangée ; sans position : barre immobile ; portée vide : commandes inactives, infobulle avec le nombre hors sélection ; au-delà de `MAX_ISSUES`, la coupe est dite.
- [ ] **Étape 2 :** implémenter ; réécrire `NAV.ERR.01` (« racine sélectionnée, depuis l'image 0 de `tr_cc` : première erreur 1.4 du manifeste ») et ses tests, `navigation.spec.ts` et `sync.e2e.ts` compris ; e2e de `NAV.ISSUE.01`. Commit `feat(nav): erreur suivante dans la sélection`.

### Task 16: liens entre vues et inventaire rejoué

**Fichiers :** `app/src/store/app.ts` (`showView`, `showBox`, `showSegments`, `openSheet`, `openSyntaxField`, `openTiming`, `showManifest`), `SettingsDialog/settingsFlow.tsx`, `ShortcutsDialog`, `inventory.ts`, `inventory.spec.ts`. Couvre `NAV.KEEP.01`.

- [ ] **Étape 1 :** chaque lien passe par `refOfView` puis `reveal` : message → Timing, Manifeste, Boîtes ; fiche → message ; segment → image. Test par lien : vue ouverte **et** nœud qui la porte choisi, portée inchangée.
- [ ] **Étape 2 :** dans `INVENTORY`, ne remplir que `node` là où il faut désormais choisir un nœud ; ni entrée ni compte retirés. Test `every former view and action is reached`, pour les 8 sources, avec `covers("NAV.KEEP.01")` ; sous-ensemble e2e : une source TS, une MP4, une HLS.
- [ ] **Étape 3 :** « Analyser cette variante » et « Reconstituer les segments non listés » sur leurs lignes ; aide des raccourcis à jour. Commit `feat(nav): liens vers la vue et le nœud qui la porte`.

### Task 17: références visuelles et finitions

**Fichiers :** `app/tests/bridge/{visual,pseudo,sweeps}.spec.ts`, instantanés ; `app/scripts/compare-mockups.mjs`.

- [ ] **Étape 1 :** `npm run visual:compare` : comparer à leurs maquettes les écrans racine, programme, PAT, audio, piste non découpée, Débits d'une piste, rapport filtré, variante non ouverte et `moov` ; écarts corrigés ou justifiés au rapport.
- [ ] **Étape 2 :** instantanés existants : ne changent que les zones touchées (arbre : lignes PMT ; onglets : fil d'Ariane), **relues une à une** avant `npm run visual:accept`. Instantanés nouveaux, fr/en × sombre/clair : programme, PAT, rapport filtré.
- [ ] **Étape 3 :** balayages : pseudo-langue, 1366 × 768, clavier seul, contraste, sur chaque niveau ; aucun texte coupé sans infobulle. Commit `test(ui): références visuelles de la navigation`.

### Task 18: mesures et documentation

**Fichiers :** `xtask/src/measure.rs`, `app/tests/tauri/measure.e2e.ts`, `docs/28-mesures-m9-0a.md`, `docs/05-feuille-de-route-mvp.md`, `docs/design/HANDOFF.md`, page d'accueil. Couvre `PERF.NAV.01`.

- [ ] **Étape 1 :** bancs `@nav`, 50 changements après l'indexation, de la sélection au rendu : `mpts_long` : onglets et Données, p95 < 200 ms ; Pistes et Débits d'une piste, p95 < 1 s. `tr_flood_5m` : rapport filtré et nombre hors sélection < 1 s, portée large et portée étroite. Critères déclarés dans `expected_criteria`.
- [ ] **Étape 2 :** indexation et TR 101 290 de `mpts_long` contre les binaires de la Tâche 0, 14 tours alternés à ordre tournant : rapport des médianes ≤ 1,02 chacun.
- [ ] **Étape 3 :** seuil manqué : optimiser ; sinon donner le chiffre au porteur, sans changer le seuil.
- [ ] **Étape 4 :** documentation : mesures ; dans le HANDOFF, les vues que la spec ajoute au tableau et N1 à N5 ; limites dans `docs/05` (autres tables des mêmes PID non décodées, sections gardées bornées, 20 000 messages pour F8) ; page d'accueil si une ligne y change, sur un seul écran. Commit `docs(m9-0a): mesures et documentation`.

### Task 19: relecture globale et clôture

- [ ] Relecture globale par le modèle le plus capable, depuis la base de la Tâche 0, en trois zones : moteur (portée, tables, débits) ; interface (store, niveaux, vues) ; exigences réécrites et tests modifiés. Puis un relecteur pour ce qui passe d'une zone à l'autre : égalité arbre/rapport/bandeau sur tout le corpus, message introuvable, vue inaccessible, sélection périmée.
- [ ] Une vague de correction, relecture ciblée ; constats non corrigés dans `docs/05`.
- [ ] CI complète (`timeout 2700 xvfb-run -a cargo xtask ci`), fuzz (`cargo xtask fuzz --jobs 6`), `cargo xtask trace` ; exigences couvertes à `implemented`, `PERF.NAV.01` selon sa mesure.
- [ ] Bilan au porteur, avec captures des niveaux et critères réécrits à relire ; fusion locale **avec son accord**. Ni poussée, ni étiquette, ni version. La suite est M9-0b.

## Auto-revue

- **Dépendances :** 0 → 1 → 2 → 3 ; 4 → 5 (la 5 emploie `pmt:<n>` de la 3) ; 6 après 1 ; 7 après 3 ; 8 après 5 ; 9 après 6 ; 10 après 7 et 9 ; 11 après 7 à 10 ; puis 12 → 13 → 14 → 15 → 16 → 17 → 18 → 19. Les Tâches 1 à 6 régénèrent toutes le contrat : pas en parallèle.
- **Tâche la plus risquée :** la 11, qui change d'un coup la source de vérité de la fenêtre. Les vues sont prêtes avant elle et l'inventaire la garde ; la 16 le rejoue en entier. Ensuite la 1, dont la porte de performance décide de la forme des index.
- **Exigences :** `NAV.SEL.01` 11, 13 · `NAV.SEL.02` 11 · `NAV.SEL.03` 11 · `NAV.SEL.04` 7, 11 · `NAV.SEL.05` 12 · `NAV.LEVEL.01` à `05` 11, 13 · `NAV.LEVEL.06`, `07` 10, 11, 13 · `NAV.LEVEL.08` 10, 11 · `NAV.LEVEL.09` 11, 13 · `NAV.BAND.01` 12 · `RPT.SCOPE.01`, `02` 1, 14 · `RPT.SCOPE.03` 1 · `RPT.SCOPE.04` 2 · `RPT.SCOPE.05` 14 · `RPT.SCOPE.06` 6, 14 · `NAV.ISSUE.01`, `02` 15 · `TS.BR.03` à `05` 6, 9 · `TS.BR.06` 9 · `NAV.TRACKS.01` 10 · `PSI.TREE.01` 3, 11 · `PSI.VIEW.01` à `03` 5, 8 · `PSI.ROBUST.01` 5, 8 · `NAV.KEEP.01` 16 · `PERF.NAV.01` 18.
- **Critères existants réécrits :** `STRUCT.TREE.01` 3 · `UI.TABS.01`, `UI.SEG.TAB.01`, `UI.SEG.TRANSPORT.01` 11 · `NAV.KEY.01` 12 · `NAV.ERR.01` 15.
