# Textes de l'interface (identifiants Fluent) — catalogue en.
# Mêmes clés, mêmes attributs et mêmes variables que fr/ui.ftl (vérifié par les tests de
# app/src/i18n) ; aucun identifiant commun avec engine.ftl. Les libellés des vues s'ajoutent au fil
# des tâches de composants, extraits des dictionnaires L.en des maquettes.

## Actions communes
action-cancel = Cancel
action-close = Close
action-retry = Retry

## Langue
lang-label = Language
lang-tip = Interface language (Ctrl+Shift+L) — applied live
lang-system = System language
lang-fr = Français
lang-en = English

## Infobulles des termes normatifs (le terme lui-même n'est jamais traduit)
term-pic_order_cnt_lsb = Least significant bits of the picture order count (POC) of the picture
term-Continuity_count_error = Incorrect continuity counter (TR 101 290, indicator 1.4)

## Erreurs du moteur (ApiError) : jamais de code système
err-no-session = No file is open.
err-session-closed = The file in question has been closed: the answer no longer applies.
err-not-ready-opening = File still opening: data not available yet.
err-not-ready-not-published = Data not published by indexing yet.
err-not-ready-not-committed = Data not saved by indexing yet.
err-not-ready-index-incomplete = Indexing not complete yet: data not available yet.
err-not-ready-job-running = Data still being computed.
err-not-ready-au-not-loaded = Picture bytes not loaded yet: show its syntax first.
err-not-ready-other = Data not available yet.
err-unknown-video = Unknown video track { $video }.
err-unknown-frame = { $order ->
    [decode] Unknown frame { $index } (decoding order) in video track { $video }.
   *[pres] Unknown frame { $index } (presentation order) in video track { $video }.
}
err-unknown-job = Unknown or already finished job.
err-invalid-request = Request rejected: field “{ $field }” is incorrect.
err-cancelled = Operation cancelled.
err-io-truncated = The file was truncated while being read.
err-io-modified = The file was modified while being read.
err-io-discarded = The file's working data has been deleted (file closed).
err-io-not-found = File or folder not found.
err-io-access-denied = Access denied: insufficient permissions on the file or its folder.
err-io-other = The file could not be read or written.
err-io-is-directory = The path is a folder: choose a file name.
err-not-decodable-before-first-rap = Picture not decodable: it precedes the first random access point.
err-not-decodable-leading-of-first-rap = Picture not decodable: it depends on missing pictures, before the first random access point.
err-not-decodable-broken-link = Picture not decodable: it depends on pictures replaced at a splice (broken link).
err-not-decodable-out-of-range = Picture not decodable: picture number outside the file.
err-not-decodable-other = Picture not decodable.
err-decode = The decoder could not render this picture.
err-unsupported-empty-file = The file is empty: nothing to analyze.
err-unsupported-unrecognized = Unrecognized or unsupported format.
err-unsupported-no-video = No video stream in this file.
err-unsupported-no-transport = Analysis not possible: this file is not a transport stream (raw elementary stream).
err-unsupported-not-reference-video = Alignment not possible: this video track is not the reference video of any program.
err-unsupported-codec = Video codec or profile not supported by the decoder.
err-unsupported-no-syntax = Syntax not available for this file format.
err-unsupported-path-not-utf8 = File path not supported: it is not valid UTF-8 text.
err-unsupported-other = Operation not supported for this file.
err-workspace = The working database could not be created or used.
err-internal = Internal engine error.

## Échecs du transport (pont ou enregistrements) : le détail technique n'est pas affiché
err-transport-disconnected = Connection to the engine lost.
err-transport-unknown-method = Request rejected by the engine: unknown operation.
err-transport-bad-request = Request rejected by the engine: malformed request.
err-transport-bytes-method = Request rejected by the engine: operation called through the wrong channel.
err-transport-mock-miss = Response missing from the demonstration recordings.
err-transport-http = The engine rejected the request.
err-transport-other = Communication with the engine failed.

## Coque : titre, menus et barre d'outils (TitleBar.dc.html)
app-name = Media Analyzer
menu-label = Main menu
menu-file = File
menu-file-tip = Open, recent files, export
menu-view = View
menu-view-tip = Show or hide the panels
menu-analysis = Analysis
menu-analysis-tip = Start, interrupt or restart analyses (coming soon)
menu-tools = Tools
menu-tools-tip = Trimming, extraction (upcoming versions)
menu-help = Help
menu-help-tip = Keyboard shortcuts, standards references (coming soon)
toolbar-label = Toolbar
tb-open = Open…
tb-open-tip = Open a TS or raw ES file: type its path
tb-recent = Recent files
tb-recent-tip = Recent files, instant reopening when the index is cached
tb-export = Export current view
tb-export-tip = Export the current view as CSV or text
tb-goto = Go to picture…
tb-goto-tip = Go to picture number (presentation index)
tb-prev-error = Previous error
tb-prev-error-tip = Go to previous error message
tb-next-error = Next error
tb-next-error-tip = Go to next error message
panels-label = Panels
panel-structure = Structure panel
panel-structure-tip = Show or hide the structure tree
panel-data = Data panel
panel-data-tip = Show or hide the Data panel
panel-report = Report panel
panel-report-tip = Show or hide the report
settings = Settings
settings-tip = Application settings
open-path-label = Path of the file to open
open-path-placeholder = Path of a TS or raw ES file
open-path-tip = Type the full path of a file, then Enter to open it
file-tip = Open file: { $path }
key-shift = Shift

## Coque : emplacements, onglets et séparateurs (Main.dc.html)
views-label = Analysis views
stream-selected = Selected stream
stream-selected-tip = PID of the stream selected in the structure tree
tab-video = Video
tab-video-tip = Decoded picture, zoom, Y/U/V components and grids
tab-syntax = Syntax
tab-syntax-tip = Bit-level syntax of active parameter sets and current access unit
tab-transport = Transport
tab-transport-tip = TR 101 290 priority 1 and 2 indicators
tab-bitrate = Bitrates
tab-bitrate-tip = Bitrate over time per PID
tab-unavailable-tip = No file open: view unavailable
region-structure = Stream structure
region-structure-tip = Structure tree of the open file
region-view = Analysis view
region-view-tip = Content of the active tab
region-data = Data
region-data-tip = Data of the current picture and of the transport
region-thumbnails = Thumbnails
region-thumbnails-tip = Thumbnails of the pictures around the current picture
region-report = Report
region-report-tip = Analysis messages of the open file
region-status = Status bar
separator-tip = Drag to resize, or use the arrow keys
rail-structure = Show the structure panel
rail-data = Show the Data panel
rail-report = Show the report

## États (LED, chargement, dialogues d'erreur : Led.dc.html, Etats.dc.html)
led-ok = OK
led-warn = Warning
led-err = Error
led-info = Information
led-run = In progress
led-off = Inactive
state-loading = Loading…
dlg-unreadable-title = This file cannot be read
dlg-unsupported-title = Format not supported yet
dlg-engine-title = The engine no longer responds
dlg-failed-title = The operation did not complete
dlg-choose-file = Choose another file…
dlg-choose-file-tip = Close this message and type the path of another file
dlg-close-tip = Close this message (Esc)
dlg-retry-tip = Retry the connection to the engine
view-retry-tip = Request the data of this view again

## Vue Vidéo (VideoView.dc.html, état « non décodable » d'Etats.dc.html)
video-toolbar = Video view tools
video-zoom = Zoom
video-zoom-in = Zoom in
video-zoom-in-tip = Zoom in, nearest-neighbour
video-zoom-out = Zoom out
video-zoom-out-tip = Zoom out
video-zoom-level = Zoom level
video-zoom-tip = Zoom level: fit to window or 50 % to 400 %
video-zoom-fit = Fit
video-zoom-fit-pct = Fit · { $pct } %
video-zoom-pct = { $pct } %
video-zoom-fit-tip = Fit the picture to the window
video-zoom-pct-tip = Zoom { $pct } %
video-comps = Components
video-y-tip = Show luma Y
video-u-tip = Show chroma U / Cb
video-v-tip = Show chroma V / Cr
video-grids = Grids
video-slices = Slices
video-slices-tip = Slice grid from slice header parsing
video-tiles = Tiles
video-tiles-tip = HEVC tile grid ({ $cols } columns × { $rows } rows)
video-tiles-none-tip = HEVC tile grid: no tiles in this picture
video-overlays = Overlays
video-soon = coming soon
video-ovl-block = Block type
video-ovl-block-tip = CU type: intra, inter, skip, merge — with instrumented decoders
video-ovl-qp = QP
video-ovl-qp-tip = Per-block QP map — with instrumented decoders
video-ovl-mv = Vectors
video-ovl-mv-tip = L0/L1 motion vectors — with instrumented decoders
video-alpha = Transparency
video-alpha-tip = Grid and overlay opacity
video-img-alt = Current decoded picture (rendered in a WebGL canvas)
video-type-tip = Picture type: I/IDR red, P green, B blue
video-dec-pres = Dec. { $dec } · Pres. { $pres }
video-mode-hardware = GPU
video-mode-software = Software
video-mode-unavailable = Decoder unavailable
video-mode-unknown = Unknown mode
video-mode-tip = Decoding mode of the displayed picture: hardware (GPU) or software
video-corrupt = corrupt
video-corrupt-tip = Picture decoded despite a stream error (corrupt AU or missing reference)
video-loading = Decoding picture { $n }…
video-loading-sub = Decoding from the previous access point
video-bad-title = Picture cannot be decoded: { $n }
video-bad-next = Go to next I picture
video-bad-next-tip = Show the next decodable I picture
video-bad-next-none-tip = No decodable I picture known after this one
video-cursor = x { $x }  y { $y }
video-cursor-none = x –  y –
video-cursor-tip = Pointer position in luma pixels
video-values = Y { $y }  U { $u }  V { $v }
video-values-none = Y –  U –  V –
video-values-tip = Sample values under the pointer ({ $bits }-bit)
video-values-reduced-tip = Picture reduced by the engine: zoom to 100 % or more to read the sample values
video-context-lost = Graphics display interrupted
video-context-lost-body = The WebGL context was lost (driver or graphics memory). The picture will be redrawn as soon as it is restored.
video-draw-failed = The picture could not be drawn.
video-where-ctb = CTB { $col },{ $row }
video-where-mb = MB { $col },{ $row }
video-where-slice = slice { $n }
video-where-tile = tile { $n }
video-where-sep = {" · "}
video-where-tip = Block (column, row), slice and tile under the pointer
video-hint = Drag: pan · Wheel: zoom · Double-click: fit
video-webgl-unavailable = Displaying the picture requires WebGL2, which is unavailable in this browser.
