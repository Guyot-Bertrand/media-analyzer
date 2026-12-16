# M7, première partie : fluidité de navigation — conception courte

Date : 2026-12-16. Approuvée par le porteur (« oui »). Branche `feat/m7-fluidite`.

## Intention

Dans l'application réelle, un pas ou un saut doit paraître immédiat. Le moteur tient déjà les
seuils ; l'interface non (`docs/13-mesures-m6b.md` §2). C'est la condition de fin du MVP la plus
incertaine, donc la première partie de M7.

**M7 est un jalon unique, « fluidité et recette »** (porteur, 2026-12-16) : fluidité (cette spec),
puis exigences encore `validated`, puis recette et publication du MVP ; ces deux parties auront leur
propre spec. L'AppImage est retirée : les paquets par distribution couvrent les cibles.
Ubuntu 22.04 est traitée avant M7, à part.

## Constats

Sonde jetable du 2026-12-16 : mode navigateur, Chromium sans GPU (SwiftShader), `uhd_big`, analyses
finies, une trentaine de pas au début du fichier. Ordres de grandeur, pas une mesure publiable.

- **Moteur hors de cause** : événement `frame` environ 25 ms après `request_frame`.
- **Repères de la barre de position : environ 55 % du temps JavaScript** des pas. À chaque rendu de
  `ThumbnailBar`, `PositionBar` appelle `markerTip` deux fois par repère (infobulle et
  `aria-label`) ; chaque appel parcourt les messages lus (`issues.rows.find`) puis traduit le texte.
  Rien de cela ne dépend de l'image courante. `ts_cbr25`, au rapport vide, n'a pas ce coût.
- **`frame_data` demandé deux fois par pas** pour la même image (`VideoView` et `DataPanel`).
- **Fenêtre seulement : 3 `request_frame` par pas** (599 pour 200, M6b), contre 1 dans le
  navigateur. Cause inconnue. Hypothèse à vérifier d'abord : la taille de la scène change puis
  revient pendant le pas, et chaque changement refait la demande.
- **Fenêtre seulement** : environ 42 ms pour les appels les plus simples. Attente dans l'IPC, ou fil
  de la page occupé par le rendu : non départagé.

## Objectifs

- PERF.STEP.01 : pas avant p95 < 100 ms, Ajusté et 100 %.
- PERF.STEP.02 : pas arrière p95 < 100 ms, max < 250 ms.
- PERF.SEEK.01 : saut p95 < 500 ms, décodage matériel.

Sur `uhd_big`, dans la fenêtre. **Verdict sur l'écran réel du porteur** (sa décision du
2026-12-16) ; l'écran virtuel (Xvfb) sert aux comparaisons avant / après.

## Hors périmètre

- Optimiser le décodage ou le dessin pour un affichage sans GPU.
- Supprimer des repères, des panneaux ou des informations pour aller plus vite.
- Abaisser un seuil : si l'un reste hors d'atteinte, la mesure et la cause reviennent au porteur.

## Approches

1. **Corriger par étapes, en remesurant après chacune** (retenue) : la cause principale est connue
   et locale à l'interface ; les suivantes se jugent mieux une fois celle-ci levée.
2. Regrouper les lectures d'un pas en un seul appel du moteur : touche le contrat figé ; n'agit pas
   sur la cause principale. Dernier recours, avec l'accord du porteur.
3. Remplacer l'IPC de Tauri par le pont local dans la fenêtre : rouvre un port, défait un choix de
   M6b ; n'agit pas non plus sur la cause principale.

Le porteur a validé l'approche 1 le 2026-12-16.

## Conception

1. **Repères** : textes calculés une seule fois par jeu de messages et par langue, message retrouvé
   par accès direct ; les repères ne sont pas rendus à nouveau quand seule l'image courante change.
   Le curseur, lui, suit chaque pas. Infobulles, clavier et lecteur d'écran inchangés.
2. **Remesure**, puis profil du reste du rendu ; corriger ce qui ressort, dans l'ordre du coût.
3. **Fenêtre** : trouver la cause des 3 `request_frame`, la corriger, puis isoler l'attente des
   appels simples.
4. **Lectures annexes** : une seule lecture de `frame_data` par image ; `report_of_frame` et les
   données annexes ne retardent pas l'image.
5. **Verdict** : campagne complète sur l'écran réel, `docs/` et statuts des exigences mis à jour.

On s'arrête dès que les trois seuils sont tenus avec une marge ; les étapes 1 à 3 sont faites dans
tous les cas.

## Vérification

- Tests de composant : un pas ne recalcule aucun texte de repère ; un pas envoie une seule
  `request_frame` et une seule `frame_data`. Ces comptes sont stables dans
  `cargo xtask ci` (en local), contrairement aux durées.
- Même compte de `request_frame` dans la fenêtre, par un test e2e Tauri.
- Image exacte (NAV.ORACLE.01) et `cargo xtask ci` verts.
- Les séries sur l'écran réel sont annoncées au porteur avant lancement : la fenêtre doit rester
  visible. Pas de reprise pour cause de charge.

## Laissé au réalisateur

Forme du cache des textes, découpage des composants, partage de `frame_data`, sous réserve du
contrat inchangé et des règles ci-dessus.
