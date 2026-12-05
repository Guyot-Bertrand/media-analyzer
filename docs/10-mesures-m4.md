# Mesures de M4 : syntaxe vidéo H.264, HEVC et MPEG-2

> Plan : `docs/superpowers/plans/2026-12-04-mvp-m4-syntaxe-video.md` (Tâche 17). Spec : `docs/superpowers/specs/2026-12-04-m4-syntaxe-video-design.md`. Branche `mvp/m4-syntaxe-video`.
> Document en cours : les sections sont remplies au fil des tâches et complétées en Tâche 17.

## 4. Exactitude

### Limite du test d'ordre des POC

`poc_order_equals_presentation_order_on_corpus` (`crates/ma-open/tests/syntax.rs`, Tâche 13) trie les entrées de chaque séquence de chaque TS H.264 et HEVC du corpus par POC calculé et retrouve l'ordre de `pres_idx`. Il passe encore quand le calcul HEVC ignore le bouclage de `slice_pic_order_cnt_lsb` (mutation `msb = prevMsb` dans `ma-h265/src/poc.rs`, 2026-12-05) : aucune séquence du corpus ne fait boucler les lsb entre deux points de reprise. Seuls les tests synthétiques prouvent le bouclage : `hevc_poc_wraps_and_ignores_non_tid0` (HEVC), `poc_type0_follows_lsb_and_wraps` et `poc_type2_is_twice_frame_num` (H.264).

### CTB de `uhd_big`

Le critère d'acceptation de DATA.SEQ.01 cite des CTB de 64 × 64 pour le TS de référence. Le `uhd_big` du corpus est codé en CTB de 32 × 32 (`log2_min_luma_coding_block_size_minus3` = 1, `log2_diff_max_min_luma_coding_block_size` = 1 chez `trace_headers`) et compte 62 000 images (1 240 s) : `sequence_data_of_the_reference_ts` vérifie la valeur du flux (32), les autres valeurs du critère, et le nombre d'images et la durée contre `ffprobe`.
