# Media Analyzer

Analyseur de flux et de fichiers vidéo pour Linux : structure d'un flux MPEG-TS (programmes,
PID, tables), d'un MP4/fMP4 (boîtes) ou d'une source HLS ou DASH, images décodées, syntaxe H.264,
HEVC et MPEG-2 Video, contrôles TR 101 290, débits et rapport des défauts. L'application s'ouvre dans une fenêtre de bureau (Tauri,
WebKitGTK) ; le mode de la 0.6, servi en local sur `127.0.0.1` et affiché dans le navigateur,
reste disponible (`media-analyzer --browser`).

Version publiée : 0.9.1 (fenêtre de bureau ; TS, MP4/MOV/fMP4, sources HLS et MPEG-DASH par URL,
téléchargement et copie locale), avant le MVP (`v1.0.0`). Pas de captures d'écran pour l'instant.

- **Installer** (Ubuntu 22.04, 24.04 et 26.04, Fedora 44) : [docs/INSTALL.md](docs/INSTALL.md) ; nouveautés de la
  version : [docs/versions/0.9.1.md](docs/versions/0.9.1.md) (en venant de la 0.7.0 : retirer
  d'abord son service, voir les notes de la [0.8.0](docs/versions/0.8.0.md)).
- **Construire et tester** depuis les sources : [BUILD.md](BUILD.md).
- **Feuille de route** : [docs/05-feuille-de-route-mvp.md](docs/05-feuille-de-route-mvp.md).

Licence : GPL-3.0-or-later ([LICENSE](LICENSE)).
