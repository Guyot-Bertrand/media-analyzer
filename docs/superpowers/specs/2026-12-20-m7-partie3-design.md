# M7, 3e partie : retours du porteur — conception

Date : 2026-12-20. Branche `feat/m7-partie3`, fille de `feat/m7-exigences` (581ef3c). Décisions prises
avec le porteur le 2026-12-20, en réponse aux questions de `docs/05-feuille-de-route-mvp.md`
(« Questions au porteur ») ; ce document les fixe.

## Intention

La 2e partie de M7 a fini avec des questions au porteur. Il a répondu ; cette partie applique ses
réponses, retire du paquet ce qui n'a plus d'usage depuis la fenêtre de bureau (M6b), fait les
corrections de code reportées pour garder valide la campagne du 2026-12-19, puis prépare une
nouvelle campagne de livraison, cette fois au calme (question 2, option a ; question 3).

**Non-buts** : aucun changement de seuil ; pas de lecture de l'horodatage des TS de 192 octets ;
pas d'alignement « propre » par vidéo (voir § 4) ; critères réécrits de M6a (question 14) vus plus
tard ; pas de fusion, d'envoi ni de tag sans accord du porteur.

## 1. Paquet : retour au lancement initial

Demande du porteur : le service de session démarré au boot, le port fixe et réglable et le jeton
réglable n'ont plus d'intérêt depuis la fenêtre de bureau ; revenir à ce qui était prévu au départ,
et désactiver le service laissé par une installation précédente.

- Retirés : `media-analyzer serve`, `media-analyzer url`, `--port`, `launcher.toml`, le fichier
  `token`, la sonde d'instance (réutilisation d'une instance sur le port), l'unité
  `media-analyzer.service` du paquet, `Mode::Serve` et `Auth::Fixed` du pont s'ils n'ont plus
  d'usage hors tests.
- `media-analyzer --browser [--no-browser] [--static DIR]` : port libre choisi par le système et
  jeton aléatoire de session (comportement du binaire `ma-bridge` d'avant 9f32f40,
  `BridgeConfig { port: 0, auth: Auth::Random, mode: Mode::Foreground, .. }`). Le navigateur est
  ouvert par la page de lancement actuelle (le jeton n'est jamais un argument de `xdg-open`) ;
  `URL: <url avec jeton>` est imprimé sur la sortie standard (commande de premier plan lancée par
  l'utilisateur, plus de journal de service). Deux lancements donnent deux instances.
- Mode fenêtre (défaut) : inchangé.
- Installation précédente : les scripts du paquet (deb `postinst`, rpm `%post`) lancent
  `systemctl --global disable media-analyzer.service` sans échouer s'il est absent. Le lien d'un
  `systemctl --user enable` (dans le dossier de l'utilisateur) n'est pas accessible au paquet : les
  notes de version et `docs/INSTALL.md` donnent `systemctl --user disable --now media-analyzer`, et
  disent que `~/.config/media-analyzer/launcher.toml` et `token` peuvent être supprimés.

## 2. Interface (questions 5 à 10)

- Q6.1 bande de 36 px : gardée. Q6.6 captures sur le vrai moteur : gardées.
- Q6.2 en-tête « Flux sélectionné » : `PID · codec profil · résolution balayage cadence`, sur le
  modèle de la maquette (`0x0100 · HEVC Main 10 · 3840 × 2160p50`) ; profil, cadence et balayage
  viennent de `SeqInfoView` (pas de changement de contrat) ; une donnée absente est omise, sans
  remplissage.
- Q6.3 / Q7 termes : les termes techniques du domaine restent en anglais (slice, tile) dans tout
  le catalogue français, export et messages de syntaxe compris ; les termes moins liés au domaine
  sont traduits : « Skip / merge » → « Saut / fusion ».
- Q6.4 clé trop longue du panneau Données : coupée avec « … » (l'infobulle de la clé reste).
- Q6.5 infobulle des sections des réglages : ne couvre plus le début de la section.
- Q8 trois comportements : confirmés, rien à changer.
- Q9 « Aller à » : Échap annule aussi l'attente de l'indexation.
- Q10 vignettes en défilement rapide : option (a), état actuel.

## 3. Outils npm (Q13)

Mettre à jour vers les versions indiquées par `npm audit`. Licences supplémentaires acceptées
(Zlib, CC-BY-3.0, MIT relevée à la main pour `css-value@0.0.1`).

## 4. Deuxième vidéo d'un programme (Q11) : compromis

Règle du porteur : quand on sélectionne une vidéo, tous les onglets montrent ses données.

**Compromis retenu pour M7** : toutes les vidéos d'un même programme partagent cadence, PTS et
images clés ; seules les informations propres aux images (résolution…) changent. Pour l'image N
d'une vidéo V2 qui n'est pas la vidéo de référence de son programme, l'alignement est celui de
l'image de la vidéo de référence de **même PTS**, rendu pour V2 (`video_pid`, `pres_idx` de V2) ;
`captions` est lu dans l'image de V2. Pas d'image de même PTS (et de même segment) dans la vidéo
de référence : réponse explicite (nouvelle raison du contrat, ajout v1), jamais une image voisine.
Jamais de partage entre deux programmes.

**Solution propre, plus tard** (notée dans `docs/05`) : segments et instants calculés pour chaque
vidéo ; chaque unité des autres pistes rapportée au repère de chaque vidéo du programme ; touche
l'indexation et la base. Elle sera nécessaire quand des vidéos d'un même programme auront des PTS,
cadences ou ruptures différentes (MV-HEVC, angles multiples, épissures propres à une vidéo).

**Sous-titres codés dans la vidéo (CEA-608/708)** : chaque vidéo porte les siens. Aujourd'hui seule
leur présence est lue (`captions`), dans l'image de la vidéo choisie, donc le compromis tient. Quand
leur texte sera décodé et aligné dans le temps (affichage, contrôles de cadence ou de continuité des
sous-titres), deux vidéos du même programme pourront porter des sous-titres différents, avec leur
propre minutage : ce besoin peut obliger à revenir à la solution propre.

## 5. Heure d'arrivée estimée (Q12)

Constat : l'outil ne lit l'heure d'arrivée dans aucun fichier ; il l'estime toujours à partir des
PCR (débit médian, `ma_ts::ArrivalClock`), y compris pour les TS de 192 octets dont l'horodatage
n'est pas lu.

- Le fichier le dit une fois : « Heure d'arrivée : estimée d'après les PCR » dans les informations
  du fichier (contrat : `ArrivalSource` ajouté, une seule valeur `Estimated` aujourd'hui, prête pour
  « du fichier » plus tard).
- Chaque message dont le contrôle lit l'heure d'arrivée (au moins 1.3, 1.5 et 2.5 ; la liste exacte
  est relevée dans le code) porte la marque « estimée » dans le rapport, dans l'interface et dans
  les exports.

## 6. Corrections reportées et mesure réseau

- Liste « À faire avant la prochaine campagne de livraison » de `docs/05`, entière : `proc.rs`
  (lecture expirée = erreur, `chief_ended` en erreur arrête le groupe, `/proc` illisible = erreur),
  marqueurs des crochets de test, `ui serve` et étapes de `ci` sous délai, `BUILD.md` (6 h),
  README et notes de version, Échap, note `not_reference_video` (devenue sans objet par le § 4).
- NFS : adresse du conteneur et dossier de montage fixes, pour qu'une seule ligne `user,noauto`
  de `/etc/fstab`, ajoutée une fois par le porteur, suffise ; la mesure monte alors le partage
  sans sudo.

## 7. Fin

Vérification complète locale (`cargo xtask ci`, campagne sous Xvfb), captures de référence et page
de comparaison refaites pour la relecture du porteur (Q5). La campagne de livraison sur l'écran
réel, au calme, n'est lancée qu'avec l'accord explicite du porteur, au moment qu'il choisit.
