# Media Analyzer

Analyseur de flux et de fichiers vidéo pour Linux : structure d'un flux MPEG-TS (programmes,
PID, tables), images décodées, syntaxe H.264, HEVC et MPEG-2 Video, contrôles TR 101 290,
débits et rapport des défauts. L'application s'ouvre dans une fenêtre de bureau (Tauri,
WebKitGTK) ; le mode de la 0.6, servi en local sur `127.0.0.1` et affiché dans le navigateur,
reste disponible (`media-analyzer --browser`).

Version publiée : 0.7.0 (fenêtre de bureau), avant le MVP (`v1.0.0`) ; la 0.8.0 est en
préparation (non publiée). Pas de captures d'écran pour l'instant.

- **Installer** (Ubuntu 22.04, 24.04 et 26.04, Fedora 44) : [docs/INSTALL.md](docs/INSTALL.md) ; nouveautés de la
  version : [docs/versions/0.7.0.md](docs/versions/0.7.0.md) ; en préparation (retrait du service
  de la 0.7.0, à faire à la mise à jour) : [docs/versions/0.8.0.md](docs/versions/0.8.0.md).
- **Construire et tester** depuis les sources : [BUILD.md](BUILD.md).
- **Feuille de route** : [docs/05-feuille-de-route-mvp.md](docs/05-feuille-de-route-mvp.md).

Licence : GPL-3.0-or-later ([LICENSE](LICENSE)).
