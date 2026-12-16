# M6b — Application Tauri — conception

Sous-plan M6b de `docs/05-feuille-de-route-mvp.md`, préparé le 2026-12-16. Le porteur a dit
« enchaine » à la question « que doit apporter une fenêtre à part » : la feuille de route est
suivie telle quelle et le comment est délégué. Toutes les décisions ci-dessous marquées
**(choix du contrôleur)** sont donc les miennes, à corriger par le porteur s'il le souhaite.

## Intention

Faire de l'interface de M6a une vraie application de bureau Linux, comme prévu par la stack
(`02-stack-technique.md` §4.1, spike `04-resultats-spike.md`) : une fenêtre à elle, le dialogue
natif d'ouverture, le dépôt d'un fichier sur la fenêtre, l'ouverture d'un fichier passé à la
commande (gestionnaire de fichiers « Ouvrir avec »). Mesurer enfin l'interface réelle là où
M6a ne pouvait pas (durées à travers le pont), et solder les reports M6b de M6a et de la 0.6.

Le mode navigateur de la 0.6 (`media-analyzer --browser`, `media-analyzer serve`) **reste** :
utile sur une machine distante, pour le service de session, et pour les tests Playwright.

## Buts

1. **Coque Tauri 2** (adaptateur mince, aucune logique métier) : commandes qui passent par
   `ma_engine::api::dispatch::call_json`, protocole `frame://` qui passe par `call_bytes`,
   événements du moteur relayés par `event_json`, services de l'hôte (`stat`, `complete`,
   `list`, `home`) repris des fonctions publiques de `ma-bridge` (`stat_path`, `complete_path`,
   `list_dir`). Un seul client par fenêtre : pas de prise de main ni de jeton (pas de port ouvert).
2. **Transport Tauri de l'interface** (`app/src/api/tauri.ts`) : `TauriTransport` et hôte
   `kind: "tauri"`, choisis par `select.ts` quand l'interface tourne dans Tauri. Le contrat
   (`contract/engine-api.ts`, v1 gelée) ne change pas.
3. **Ouverture native** : dans la fenêtre Tauri, « Ouvrir un fichier » (bouton, menu, Ctrl+O)
   ouvre le dialogue natif (`tauri-plugin-dialog`, filtre TS / ES connus + « Tous les
   fichiers ») ; la fenêtre intégrée de M6a reste celle du mode navigateur.
4. **Dépôt d'un fichier** sur la fenêtre (accueil et écran principal) : il l'ouvre
   (UI.WELCOME.01, premier critère). Plusieurs fichiers déposés : le premier, avec un message.
   Un dossier déposé : refusé avec un message.
5. **Fichier passé à la commande** : `media-analyzer <fichier>` ouvre la fenêtre sur ce
   fichier ; le `.desktop` passe `%f` et déclare `MimeType=video/mp2t;video/MP2T;`. Une
   2e commande pendant qu'une fenêtre est ouverte donne le fichier à la fenêtre existante et
   la met au premier plan (`tauri-plugin-single-instance`) **(choix du contrôleur)**.
6. **Lancement** **(choix du contrôleur)** : `media-analyzer` sans option ouvre désormais la
   fenêtre ; `media-analyzer --browser` garde le comportement de la 0.6 (pont, port 27820,
   navigateur) ; `serve` ne change pas. Si la fenêtre ne peut pas s'ouvrir (pas d'affichage,
   WebKitGTK en échec), le message (terminal, ou `notify-send` comme en 0.6) propose
   `--browser`. Fenêtre et pont peuvent tourner en même temps (dossiers de travail par
   instance, verrous de `ma-store`). Fermer la fenêtre arrête l'application ; « Quitter
   l'application » ferme la fenêtre.
7. **Tests bout en bout** WebdriverIO + `tauri-driver` + Xvfb (validés au spike, 20/20), dans
   `cargo xtask ci` : parcours critiques — ouverture d'un fichier passé à la commande, image
   affichée vérifiée par les pixels du canvas après un saut et des pas, dépôt d'un fichier
   (événement de dépôt injecté par un crochet de test, comme le dialogue : WebDriver ne pilote
   ni l'un ni l'autre ; les crochets n'existent qu'avec la feature `test-hooks`), dialogue
   d'ouverture (résultat injecté), rapport, quitter.
8. **Mesures de l'interface réelle** dans la fenêtre Tauri, nouveau document
   `docs/13-mesures-m6b.md` :
   - pas suivant / précédent et saut, côté interface (PERF.STEP, seuil 100 ms p95 ; saut 500 ms) ;
   - affichage du rapport sous 1 s sur `tr_flood` (RPT.SCALE.01) ;
   - cadence d'une mise à jour par seconde du TR 101 290 partiel (TS.TR.PARTIAL.01) ;
   - pas qui suit un lot de vignettes lointaines (report de M5, ~210 ms aujourd'hui) ;
   - `index_complete` sur le fil appelant à l'annulation, agrégat de l'arbre sur `mpts_long`,
     page du rapport (`frame_at` par ligne) ;
   - mémoire de l'application complète (processus WebKit compris) face au seuil de 2 Go, et
     consommation au repos de la fenêtre.
   Mêmes mesures en mode navigateur quand elles s'y prêtent, pour comparer. Chaque exigence
   passe à `verified` si son critère est tenu ; sinon elle reste `validated` avec une note
   datée et un report. Garde de charge de la machine partagée : celle des plans précédents.
9. **Vignettes au repos** (report de M5) : les vignettes ne sont demandées qu'au repos de la
   navigation (aucun pas ni saut en attente depuis 150 ms, même délai que la molette), pour
   qu'un lot ne déplace plus la session de décodage d'un pas en cours. Objectif : pas suivant
   p95 ≤ 100 ms même quand des vignettes lointaines sont en attente. Pas de 2e décodeur
   (exclu par la spec de M5 §3.3).
10. **Repère de l'image courante sur le graphe des débits** (TS.BR.02) : une ligne verticale à
    l'arrivée de l'image courante, qui suit la navigation.
11. **Paquets** : le `.deb` et le `.rpm` embarquent la fenêtre (dépendance WebKitGTK 4.1 calculée
    automatiquement), CI de tag adaptée (paquets de développement WebKitGTK, vérification en
    conteneur : bibliothèques résolues, `--version`, `serve` comme en 0.6). Version de l'espace
    de travail **0.7.0** ; tag et publication seulement avec l'accord du porteur.
12. **Reports M6b de M6a et de la 0.6** à solder dans cette étape (liste en annexe) ; ce qui ne
    peut pas l'être est justifié dans `docs/05`.

## Non-buts

- Changement du contrat v1 (donc : « Valeurs par défaut » des réglages, colonne « Mesure max /
  seuil », journaux persistants SET.LOG.01 restent hors étape, réécrits comme reports en M7 ou
  après le MVP).
- Décisions réservées au porteur : SYN.ERR.01 (rouge ou orange), reformulation de SET.LOG.01,
  écarts aux maquettes (`12-revue-m6a.md`). Elles restent ouvertes.
- AppImage, comparaison visuelle aux maquettes, garde de livraison (M7) ; Fedora 45.
- Profil `perf` de l'indexation (droits indisponibles) ; menus natifs de la fenêtre (le menu de
  l'interface suffit) ; plusieurs fenêtres ; mise à jour automatique.

## Approches

1. **Crate `ma-desktop` (lib Tauri) appelée par le binaire `media-analyzer`** (retenue,
   **choix du contrôleur**) : un seul binaire livré, comme en 0.6 ; l'interface construite
   (`app/dist`) embarquée dans le binaire par Tauri (`frontendDist`) en mode fenêtre, servie
   depuis `/usr/share/media-analyzer/app` en mode navigateur. `ma-app` garde le lancement,
   `ma-desktop` ne sait que monter la fenêtre sur un `Engine`.
2. `src-tauri` séparé (`app/src-tauri`, binaire `media-analyzer-window`) et empaqueteur de Tauri :
   deux binaires et deux chaînes de paquets à tenir à côté de cargo-deb / cargo-generate-rpm.
   Écartée.
3. Pas de Tauri, fenêtre du navigateur en mode application (`--app=`) : ni dialogue natif ni
   chemin d'un fichier déposé, ce qui est l'objet même de M6b. Écartée.

## Transport `frame://`

- URL : `frame://localhost/<méthode>?q=<requête JSON encodée>` (méthodes de
  `EngineByteMethods`, mêmes noms que `/bytes/<méthode>` du pont).
- Réponse **toujours 200** (WebKitGTK rend toute autre réponse en `TypeError: Load failed`,
  spike §3.3) : en-tête `x-ma-status: ok | not-ready | error`, corps = octets, vide, ou erreur
  JSON (`ApiError` ou erreur de transport, mêmes formes que le pont). `null` côté
  `Transport.bytes` pour `not-ready`.
- Le protocole n'est enregistré que pour la fenêtre de l'application et ne sert rien d'autre
  que `call_bytes`.

## Sécurité

- Pas de port ouvert en mode fenêtre. Capacités Tauri minimales (commandes de l'adaptateur,
  dialogue d'ouverture, événements) ; aucune URL distante chargée ; CSP stricte, mêmes règles
  que les en-têtes du pont (`frame-ancestors 'none'`, pas de `unsafe-eval`).
- Les crochets de test (dépôt, dialogue injectés) n'existent qu'avec la feature `test-hooks`,
  jamais dans le binaire livré (test du paquet qui le vérifie, comme pour `ma-bridge`).

## Risques connus

- WebKitGTK sous Wayland : fenêtre blanche selon les pilotes (rendu DMA-BUF). Le lanceur ne
  pose aucune variable par défaut ; la notice dit comment contourner
  (`WEBKIT_DISABLE_DMABUF_RENDERER=1`) et le message d'échec renvoie à `--browser`.
- `WEBGL_debug_renderer_info` masqué : l'accélération de WebGL ne se vérifie pas par là (le
  dessin est négligeable, spike §2.2).
- Captures sous Xvfb : par WebDriver (`saveScreenshot`), pas par `xwd`.

## Ce qui reste au plan

Découpage en tâches, noms des commandes Tauri et du crochet de test, forme exacte des
événements Tauri, organisation des specs WebdriverIO, protocole de mesure détaillé (nombre de
pas, fichiers du corpus généré et public ; jamais le corpus privé).

## Annexe — reports soldés dans l'étape

D'après `docs/05`, « Reports de M6a » et « Reports de l'étape Paquets 0.6 » :

- Pont : maintien du WebSocket (Ping/Pong, Close) ; paramètre `token` de l'URL de connexion
  retiré (le navigateur passe par le sous-protocole, la fenêtre n'a pas de jeton)
  **(choix du contrôleur)** ; `host/info` relu à chaque reconnexion ; commentaires de doc sans le
  préfixe `/media-analyzer/` ; chemin `//` de `static_file` commenté et testé.
- Interface : rejeu de `early` avant le premier événement `session` ; fermeture d'un menu quand
  le focus part sans `relatedTarget` ; indicateur de focus de la barre des vignettes ;
  découpage de `ThumbnailBar.tsx` et `FileBrowser.tsx` ; `restoreFocus` déconnecté au
  démontage ; relecture superflue de `frames_window` ; espions muets de `boot.test.ts` ;
  bannière de proposition d'analyse qui ne décale plus la vue Transport (place réservée)
  **(choix du contrôleur)**, et retrait de la course latente des specs e2e « à la demande ».
- Balayages d'infobulles, de tabulation et de pseudo-langue étendus à la fenêtre Tauri (dialogue
  natif exclu : hors de l'interface) et aux largeurs 1280 et 1600 px en plus de 1920.
- Binaire : erreurs d'usage de clap en français ; attente du nettoyage d'un dossier de travail
  personnalisé ; `--remap-path-prefix` dans `cargo xtask package`.
- Moteur et outillage : doublons de `cargo deny` réduits ou justifiés ; test `held_writer_*`
  déterministe ; clone de `TsStructure` toutes les 50 ms mesuré (corrigé s'il pèse).
- Paquets et CI : dossiers déclarés du rpm ; test d'identité récursif sur `packaging/` ;
  `kill -TERM` gardé dans la vérification ; délai de `verify-rpm` relevé.
- Reste ouvert, avec raison dans `docs/05` : `token = true` avec un navigateur confiné (portail
  `OpenURI`, sans objet en mode fenêtre), libclang 21 / Fedora 45 (rsmpeg), profil `perf`.
