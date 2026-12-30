# Textes de l'interface (identifiants Fluent) — catalogue en.
# Mêmes clés, mêmes attributs et mêmes variables que fr/ui.ftl (vérifié par les tests de
# app/src/i18n) ; aucun identifiant commun avec engine.ftl. Les libellés des vues s'ajoutent au fil
# des tâches de composants, extraits des dictionnaires L.en des maquettes.

## Actions communes
action-cancel = Cancel
action-close = Close
action-retry = Retry

## Langue
lang-fr = Français
lang-en = English

## Infobulles des termes normatifs (le terme lui-même n'est jamais traduit)
term-pic_order_cnt_lsb = Least significant bits of the picture order count (POC) of the picture
term-Continuity_count_error = Incorrect continuity counter (TR 101 290, indicator 1.4)
term-profile_idc = Profile the stream conforms to
term-level_idc = Level the stream conforms to
term-nal_unit_type = Type of the NAL unit
term-slice_pic_order_cnt_lsb = Least significant bits of the picture order count (POC) of the picture, HEVC slice header
term-reserved_zero_2bits = Reserved bits, equal to 0 in a conforming stream
term-TS_sync_loss = Loss of synchronization: two or more consecutive corrupted 0x47 sync bytes (TR 101 290, indicator 1.1)
term-Sync_byte_error = Sync byte not equal to 0x47 (TR 101 290, indicator 1.2)
term-PAT_error = PAT missing for longer than the threshold, table_id other than 0x00 or scrambled PAT (TR 101 290, indicator 1.3)
term-PMT_error = PMT missing for longer than the threshold or scrambled (TR 101 290, indicator 1.5)
term-PID_error = Referenced PID missing for longer than the threshold, 5 s by default (TR 101 290, indicator 1.6)
term-Transport_error = transport_error_indicator set to 1 in the packet header (TR 101 290, indicator 2.1)
term-CRC_error = Wrong CRC 32 in a table (CAT, PAT, PMT, NIT, EIT, BAT, SDT, TOT) (TR 101 290, indicator 2.2)
term-PCR_repetition_error = Interval between two PCRs above the threshold, 40 ms by default (TR 101 290, indicator 2.3a)
term-PCR_discontinuity_indicator_error = Gap between two PCRs above the threshold, 100 ms by default, without discontinuity_indicator (TR 101 290, indicator 2.3b)
term-PCR_accuracy_error = PCR accuracy outside ±500 ns by default (TR 101 290, indicator 2.4)
term-PTS_error = Interval between two PTSs above the threshold, 700 ms by default (TR 101 290, indicator 2.5)
term-CAT_error = Scrambled packet without a CAT, or wrong table_id on PID 0x0001 (TR 101 290, indicator 2.6)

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
err-unknown-download = The engine no longer tracks this download: it was restarted, or the download ended long ago.
err-invalid-request = Request rejected: field “{ $field }” is incorrect.
err-cancelled = Operation cancelled.
err-io-truncated = The file was truncated while being read.
err-io-modified = The file has changed since it was opened (still being recorded, or written again). Open it again to analyse it.
err-io-discarded = The file's working data has been deleted (file closed).
err-io-not-found = File or folder not found.
err-io-access-denied = Access denied: insufficient permissions on the file or its folder.
err-io-other = The file could not be read or written.
err-io-is-directory = The path is a folder: choose a file name.
err-io-opened-media = This file is part of the open content: the export would have replaced it. Nothing was written; choose another name.
err-not-decodable-before-first-rap = Picture not decodable: it precedes the first random access point.
err-not-decodable-leading-of-first-rap = Picture not decodable: it depends on missing pictures, before the first random access point.
err-not-decodable-broken-link = Picture not decodable: it depends on pictures replaced at a splice (broken link).
err-not-decodable-out-of-range = Picture not decodable: picture number outside the file.
err-not-decodable-start-lost = Picture not decodable: its start was not read, and what remains cannot be decoded.
err-not-decodable-absent-segment = Picture not decodable: it may depend on pictures of a missing segment.
err-not-decodable-missing-reference = { $missing ->
    [unknown] Picture not decodable: it may depend on a lost or damaged picture.
   *[other] Picture not decodable: it may depend on picture { $missing }, lost or damaged.
}
err-not-decodable-other = Picture not decodable.
err-decode = The decoder could not render this picture.
err-unsupported-empty-file = The file is empty: nothing to analyze.
err-unsupported-unrecognized = Unrecognized or unsupported format.
err-unsupported-no-video = No video stream in this file.
err-unsupported-no-transport = Analysis not possible: this file is not a transport stream (raw elementary stream).
err-unsupported-not-reference-video = Alignment not possible: no program declares this video track.
err-unsupported-no-reference-frame = No picture at the same instant in the reference video of the program: alignment not possible for this picture.
err-unsupported-codec = Video codec or profile not supported by the decoder.
err-unsupported-no-syntax = Syntax not available for this file format.
err-unsupported-encrypted = Encrypted variant: pictures are indexed and navigable, never decoded.
err-unsupported-not-ott = Operation only possible on OTT content (HLS or DASH manifest).
err-unsupported-not-mp4 = Operation only possible on an MP4 (ISO BMFF) file.
err-unsupported-not-fragment = An initialization segment can only be designated for a fragment opened on its own.
err-unsupported-not-copied = Not in the local copy: this variant, rendition or Representation has no file in the copy (not selected, impossible to copy, copy failed, or files removed since). To analyze it, open the original manifest or make the copy again.
err-init-incompatible = Initialization segment refused; the fragment stays open.
err-download = Download failed.
err-manifest = Unreadable manifest.
err-unsupported-path-not-utf8 = File path not supported: it is not valid UTF-8 text.
err-unsupported-other = Operation not supported for this file.
err-workspace = The working database could not be created or used.
err-settings-changed = The settings changed while saving: nothing was written, try again.
err-internal = Internal engine error.

## Échecs du transport (pont ou enregistrements) : le détail technique n'est pas affiché
err-transport-disconnected = Connection to the engine lost.
err-transport-token = Bridge token missing or refused: relaunch “media-analyzer --browser” and open the URL it prints.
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
menu-analysis-tip = Run or interrupt the analyses
menu-help = Help
menu-help-tip = Keyboard shortcuts, diagnostic, version
menu-analysis-run = Run TR 101 290 and bitrates
menu-analysis-run-tip = Run the TR 101 290 and bitrate analyses in a single pass over the file
menu-analysis-run-busy-tip = A transport analysis pass is running: interrupt it first
menu-analysis-syntax = Check syntax
menu-analysis-syntax-tip = Check the syntax of the whole file (messages in the report)
menu-analysis-syntax-done-tip = The syntax check is running or finished
menu-analysis-stop = Interrupt
menu-analysis-stop-tip = Interrupt the running analyses: transport pass (TR 101 290 and bitrates), syntax check, timing and buffers
menu-analysis-stop-none-tip = No analysis is running
menu-analysis-no-file-tip = No file ready: nothing to analyse
menu-help-shortcuts = Keyboard shortcuts
menu-help-shortcuts-tip = Show the list of keyboard shortcuts
menu-help-about = About
menu-help-about-tip = Application version
menu-diagnostic = Export a diagnostic…
menu-diagnostic-tip = Write a text file with no real name or content, to pass on so that a defect can be studied
menu-diagnostic-none-tip = Export a diagnostic: no file open
tb-recent-none-tip = No recent file
shortcuts-title = Keyboard shortcuts
shortcuts-group-nav = Moving between frames
shortcuts-group-screen = Main screen
shortcuts-tabs = View no. (Video, Syntax, Transport, Bitrates)
shortcuts-group-video = Video view
shortcuts-group-syntax = Syntax view
shortcuts-group-report = Report
shortcuts-video-alpha-up = Grids more visible
shortcuts-video-alpha-down = Grids more transparent
shortcuts-syntax-next = Next search result
about-title = About
about-tagline = video stream analyser
about-version = Version
about-version-unknown = Unknown version: the host did not answer
info-dlg-close-tip = Close this window
toolbar-label = Toolbar
tb-open = Open…
tb-open-tip = Open a file: TS, raw ES, MP4/MOV/fMP4, HLS playlist or DASH MPD
tb-recent = Recent files
tb-recent-tip = Reopen a recently opened file
tb-export = Export current view
tb-export-tip = Export as CSV or text the content of the current view, the file structure or the current frame data
tb-export-video-tip = The Video view has no content to export (decoded picture): choose Syntax, Transport or Bitrates
tb-export-none-tip = Export current view: no file open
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
open-path-placeholder = Path of a folder, or of a TS or raw ES file
open-path-tip = Type or paste a path: Enter goes into a folder or opens a file
file-tip = Open file: { $path }
titlebar-opening = Opening { $path }…
key-shift = Shift

## Coque : emplacements, onglets et séparateurs (Main.dc.html)
views-label = Analysis views
stream-selected = Selected stream
stream-selected-tip = PID of the stream selected in the structure tree
stream-head-size = { $width } × { $height }
tab-video = Video
tab-video-tip = Decoded picture, zoom, Y/U/V components and grids
tab-syntax = Syntax
tab-syntax-tip = Bit-level syntax of active parameter sets and current access unit
tab-transport = Transport
tab-transport-tip = TR 101 290 priority 1 and 2 indicators
tab-bitrate = Bitrates
tab-bitrate-tip = Bitrate over time per PID
tab-unavailable-tip = No file open: view unavailable
tab-led-tip = { $tip } — state: { $state }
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
dlg-not-copied-title = Content missing from the local copy
dlg-engine-title = The engine no longer responds
dlg-failed-title = The operation did not complete
dlg-choose-file = Choose another file…
dlg-edit-url = Edit URL…
dlg-edit-url-tip = Close this message and correct the URL you typed
dlg-choose-file-tip = Close this message and type the path of another file
dlg-close-tip = Close this message (Esc)
dlg-retry-tip = Retry the connection to the engine
view-retry-tip = Request the data of this view again

## Vue Vidéo (VideoView.dc.html, état « non décodable » d'Etats.dc.html)
video-toolbar = Video view tools
video-zoom = Zoom
video-zoom-in = Zoom in
video-zoom-in-tip = Zoom in, nearest-neighbor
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
video-bad-report = Show in report
video-bad-report-tip = Select the engine message about this picture in the report (reopened if collapsed)
video-bad-report-failed = Picture messages could not be read: { $reason }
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

## Navigation: thumbnails, buttons, "Go to", modes and position bar (Thumbnails.dc.html)
nav-back = Backward navigation
nav-forward = Forward navigation
nav-first = First
nav-first-tip = First decodable picture in file
nav-prev-intra = Previous I
nav-prev-intra-tip = Previous I picture (presentation order)
nav-prev = Previous picture
nav-prev-tip = Previous picture of the navigation mode
nav-next = Next picture
nav-next-tip = Next picture of the navigation mode
nav-next-intra = Next I
nav-next-intra-tip = Next I picture (presentation order)
nav-last = Last
nav-last-tip = Last decodable picture in file
key-home = Home
key-end = End
key-left = ←
key-right = →
key-ctrl-left = Ctrl+←
key-ctrl-right = Ctrl+→
thumbs-label = Thumbnails
thumb-label = Picture { $pres } ({ $type })
thumb-pres = p { $pres }
thumb-undecodable = not decodable
thumb-tip-indexes = Dec. { $dec } · Pres. { $pres }
thumb-tip-offset = Position: { $offset } B
thumb-tip-packet = Packet #{ $packet }
thumb-tip-pts = PTS { $pts }
thumb-tip-pts-estimated = PTS { $pts } (estimated, missing from the stream)
thumb-tip-no-pts = PTS: missing from the stream
thumb-tip-sep = {" · "}
thumb-tip-undecodable = Picture not decodable: it precedes the first access point or depends on a missing picture
thumb-tip-damaged = Bytes of this picture were lost in the transport
thumb-label-degraded = { $type }, degraded
thumb-label-undecodable = { $type }, not decodable
type-unknown = unknown type
type-unknown-tip = Unknown picture type: the header that gives it was not read
# Lost or degraded picture (thumbnail, Video view, Data panel; M8f-bis)
lost-label-start = Start lost
lost-label-not-read = Start not read
lost-label-capture = Cut at start of file
lost-label-nothing = Lost
lost-label-about = { $n ->
    [one] About { $n } picture lost
   *[other] About { $n } pictures lost
}
lost-label-unknown = Loss, unknown number of pictures
lost-degraded = Degraded
lost-why-slice-start = The start of this picture's data was lost in the transport: it cannot be decoded.
lost-why-pes-start = The first packet of this picture is missing (lost or unreadable): it cannot be decoded.
lost-why-nothing = This picture was entirely lost in the transport: its place is deduced from the neighbouring pictures.
lost-why-capture-start = The file starts in the middle of this picture: this is normal for a capture taken while on air.
lost-why-before-pmt = The start of this picture is before the table (PMT) that declares the video, and was not read.
lost-why-about = { $n ->
    [one] Long loss in the transport: about { $n } picture is missing here.
   *[other] Long loss in the transport: about { $n } pictures are missing here, shown as a single entry.
}
lost-why-unknown = { $why ->
    [clock_break] The counter and the clock change here (loss, or files joined end to end): the number of missing pictures cannot be deduced.
    [variable_rate] Loss here: the rate of the neighbouring pictures is not regular, or not established, and the number of missing pictures cannot be deduced.
    [unequal_durations] Pictures were lost here: they do not all have the same duration, and several numbers are possible.
   *[several_losses] Pictures were lost here: several losses follow each other, and their number cannot be deduced.
}
lost-bytes = { $n ->
    [0] No bytes received
    [one] { $n } byte received
   *[other] { $n } bytes received
}
lost-packets = { $n ->
    [one] At least { $n } packet lost
   *[other] At least { $n } packets lost
}
lost-packets-unknown = Unknown number of packets lost
lost-pts-estimated = PTS { $pts } (estimated)
lost-pts-unknown = PTS unknown
lost-numbers-approximate = The numbers of the following pictures are approximate.
lost-depends-segment = May depend on pictures of a missing segment
lost-depends = { $state ->
    [lost] May depend on picture { $n }, whose start is missing
   *[damaged] May depend on picture { $n }, damaged
}
thumb-recenter = Recenter
thumb-recenter-tip = Bring the bar back to the current frame without changing frames
nav-mode = Navigation mode
nav-mode-tip = Pictures shown in the thumbnail bar and stepped through by "previous" and "next"
nav-mode-all = All
nav-mode-all-tip = All pictures
nav-mode-rap = RAP
nav-mode-rap-tip = Random access points only: IDR, CRA, BLA, recovery point, MPEG-2 I picture
nav-mode-intra = I only
nav-mode-intra-tip = I pictures only
nav-message-no-frame = This message is not about a picture that can be shown.
nav-no-next-issue = No error or warning after this picture.
nav-no-prev-issue = No error or warning before this picture.
goto = Go to
goto-aria = Go to picture number (presentation index)
goto-tip = Presentation index of the picture, then Enter
goto-not-a-number = "{ $value }" is not a picture index: type a positive whole number.
goto-beyond-end = Picture { $n } is beyond the last picture in the file.
goto-pending = Waiting for indexing: picture { $n }
goto-index-stopped = Indexing stopped before picture { $n }.
goto-no-answer = No answer from the engine for picture { $n }: try "Go to" again.
goto-not-ready = The file is not ready yet: try "Go to" again in a moment.
bar-label = Position bar
bar-tip = Position in file: click to jump. Markers: errors (red), warnings (orange)
bar-not-indexed = Hatched part: file not indexed yet
bar-markers-failed = Markers incomplete: { $reason }
thumb-render-unavailable = Thumbnail not drawn: WebGL2 unavailable in this browser
nav-issues-unavailable = Message list unavailable: { $reason }
nav-issues-reading = Messages are still being read; try again in a moment.
nav-issues-truncated = Nothing else among the first { $n } messages read; later ones are not searched.
bar-markers-truncated = Markers of the first { $n } messages only
bar-marker-more = { $message } (+{ $more } at the same place)
bar-events = Variant events
bar-event = { $n ->
    [one] { $count } event: Enter to show it in Segments › Events and go to its picture
   *[other] { $count } events at the same place: Enter to show the first one in Segments › Events and go to its picture
}
bar-event-manifest = { $n ->
    [one] { $count } manifest event: Enter to show it in Segments › Events and go to its picture
   *[other] { $count } events at the same place, some from the manifest: Enter to show the first one in Segments › Events and go to its picture
}
bar-ott-tip = Thin lines: segment boundaries (click to go to the start of the segment). Hatched areas: reconstructed segments. Diamonds above: events
bar-ott-failed = Segment marks unavailable: { $reason }

## Panneau Données (DataPanel.dc.html)
data-title = Data
data-hide = Hide
data-hide-tip = Collapse the Data panel
data-tabs = Data sections
data-tab-seq = Sequence / Picture
data-tab-seq-tip = Sequence parameters and current picture
data-tab-ts = Transport
data-tab-ts-tip = Timestamps and position in the Transport Stream, other tracks aligned on the picture
data-empty = No current picture
data-empty-body = Open a file: the current picture’s data is shown here.
data-soon = coming soon
data-copy-tip = Click to copy the value
data-copied = Copied: { $value }
data-copy-failed = Copy refused by the browser: { $reason }
data-group-seq = Sequence
data-group-pic = Picture
data-group-stats = Prediction statistics
data-group-ts = Transport
data-group-pos = Position
data-group-timing = Picture timing
data-group-tracks = Other tracks of the picture
data-group-mp4 = Track
data-mp4-track = Track ID
data-mp4-track-tip = track_ID (tkhd)
data-mp4-sample = Sample ID
data-mp4-sample-tip = Sample number in the track, from 1
data-mp4-timestamp = Timestamp
data-mp4-timestamp-tip = Decoding time, in the track timescale (mdhd)
data-mp4-cts = CTS offset
data-mp4-cts-tip = composition_time_offset (ctts or trun)
data-mp4-position = Position
data-mp4-position-tip = Sample offset in the file (stco / trun data_offset)
data-mp4-chunk = Chunk
data-mp4-chunk-tip = Chunk holding the sample (stsc), or fragment of a fragmented MP4
data-mp4-fragment = fragment { $n }
data-group-segment = Segment
data-group-events = Events active at this picture
data-group-manifest = Master manifest
data-group-manifest-dash = MPD
data-group-variant = Selected variant
data-group-rendition = Selected rendition
data-codec = Codec
data-codec-tip = Coding standard of the video stream
data-profile = Profile
data-profile-tip = Profile of the active sequence (general_profile_idc, profile_idc or profile_and_level_indication)
data-level = Level / tier
data-level-tip = Level of the active sequence; tier in HEVC (general_tier_flag), “—” outside HEVC
data-resolution = Resolution
data-resolution-tip = Displayed width × height, cropping applied (SPS or sequence_header)
data-fps = Frame rate
data-fps-tip = Frames per second (VUI or frame_rate_code) and scan of the sequence
data-fps-value = { $fps } fps · { $scan ->
    [progressive] progressive
    [interlaced] interlaced
   *[other] unknown scan
}
data-aspect = SAR / DAR
data-aspect-tip = Sample aspect ratio (SAR) and display aspect ratio (DAR)
data-chroma = Chroma
data-chroma-tip = Chroma format (chroma_format_idc or chroma_format)
data-depth = Bit depth
data-depth-tip = Bits per luma and chroma sample
data-depth-same = { $bits }-bit luma / chroma
data-depth-split = { $luma }-bit luma · { $chroma }-bit chroma
data-ctb = CTB size
data-ctb-tip = Size of a CTB in luma samples (HEVC), “—” outside HEVC
data-frames = Pictures
data-frames-lost = { $n }, { $lost } of them with their start not read
data-frames-tip = Number of pictures indexed in the stream
data-duration = Duration
data-duration-tip = Duration of the video track from the index (first to last PTS + 1 picture)
data-bitrate = Average bitrate
data-bitrate-tip = Average bitrate of the video track from the index
data-type = Type
data-type-tip = Picture type and nal_unit_type of the first slice
data-decode = Decoding index
data-decode-tip = Picture rank in decoding order (0 = first picture in file)
data-pres = Presentation index
data-pres-tip = Rank in display order — used by “Go to” (Ctrl+G)
data-poc = POC
data-poc-tip = PicOrderCntVal computed from the previous access point (H.264 §8.2.1, H.265 §8.3.1)
data-tref = temporal_reference
data-tref-tip = Temporal reference of the picture (MPEG-2, picture_header)
data-size = Size
data-size-tip = Access unit size, NAL headers included
data-size-value = { $n } bytes
data-structure = Structure
data-structure-tip = Frame, field or field pair (pic_struct, field_seq_flag, picture_structure)
data-structure-value = { $s ->
    [top_field] Top field
    [bottom_field] Bottom field
    [field_pair] Field pair
    [mbaff] MBAFF frame
   *[frame] Frame
}
data-scan = Scan
data-scan-tip = Picture scan: progressive or interlaced
data-scan-value = { $scan ->
    [progressive] Progressive
    [interlaced] Interlaced
   *[other] Unknown
}
data-slices = Slices · tiles
data-slices-tip = Number of slices of the picture and tile grid (columns × rows, HEVC)
data-params = Parameter sets present
data-params-tip = Parameter set units present in this access unit
data-timecode = Timecode
data-timecode-tip = Timecode carried by the picture (SEI or group_of_pictures_header)
data-afd = AFD
data-afd-tip = active_format of the “DTG1” user data
data-stat-intra = Intra
data-stat-inter = Inter
data-stat-skip = Skip / merge
data-stat-tip = With instrumented decoders (later versions)
data-tab-manifest = Manifest
data-tab-manifest-tip = Properties of the master manifest and of the playlist selected in the tree
data-tab-manifest-dash-tip = Properties of the MPD
data-seg-n = No.
data-seg-n-tip = Segment rank in the variant (0 = first known segment), out of the number of segments
data-seg-seq = Sequence
data-seg-seq-tip = Media sequence number (EXT-X-MEDIA-SEQUENCE + rank, RFC 8216 §4.3.3.2)
data-seg-uri = URI
data-seg-uri-tip = Segment file name; click to copy the full URL, credentials included
data-seg-origin = Origin
data-seg-origin-tip = Listed: in the manifest. Reconstructed: found on the server, outside the manifest
data-seg-start = Start
data-seg-start-tip = Segment start within the variant
data-seg-duration = Duration
data-seg-duration-tip = Declared EXTINF duration, or “≈” measured on PTS for a reconstructed segment
data-seg-duration-declared = { $value } · declared
data-seg-duration-measured = { $value } · measured
data-seg-show = Show in Segments
data-seg-show-tip = Show this segment in the Segments tab table
data-events-none = No event active at this picture
data-event-unfold-tip = Unfold: hexadecimal data
data-event-fold-tip = Fold the data
data-event-time = Time
data-event-duration = Duration
data-event-show = Show in Events
data-event-show-tip = Show this event in Segments › Events
data-event-line = Manifest, line { $line }
data-event-line-tip = Show this event’s tag in the Manifest view
data-man-url = URL
data-man-url-tip = Master manifest URL, credentials included
data-man-format = Format
data-man-format-tip = Manifest format
data-man-type = Type
data-man-type-tip = Live: at least one playlist has no EXT-X-ENDLIST
data-man-live = Live (no EXT-X-ENDLIST)
data-man-vod = VOD (closed list)
data-man-variants = Variants
data-man-variants-tip = EXT-X-STREAM-INF of the master manifest, including those whose playlist is unreachable
data-man-variants-value = { $n ->
    [one] { $count } variant
   *[other] { $count } variants
}{ $unreachable ->
    [0] {""}
    [one] {" · 1 unreachable"}
   *[other] {" · "}{ $failed } unreachable
}
data-man-renditions = Renditions
data-man-renditions-tip = EXT-X-MEDIA of the master manifest
data-man-encryption = Encryption
data-man-encryption-tip = EXT-X-KEY with a method other than NONE
data-man-encrypted = encrypted (EXT-X-KEY)
data-man-clear = none
data-var-name = Variant
data-var-name-tip = Variant selected in the tree
data-var-bandwidth = Bitrate
data-var-bandwidth-tip = Declared BANDWIDTH (EXT-X-STREAM-INF), in bits per second
data-var-codecs = Codecs
data-var-codecs-tip = Declared CODECS (EXT-X-STREAM-INF)
data-var-listed = Listed duration
data-var-listed-tip = Sum of the playlist’s EXTINF
data-var-reconstructed = Reconstructed
data-var-reconstructed-tip = Known reconstructed segments (found on the server, outside the manifest)
data-var-access = Playlist
data-var-access-tip = Reading of the variant playlist
data-var-reachable = read
data-var-unreachable = unreachable: { $reason }
data-rend-access-tip = Reading of the rendition playlist
data-rend-name = Name
data-rend-name-tip = Rendition NAME (EXT-X-MEDIA)
data-rend-kind = Kind
data-rend-kind-tip = Rendition TYPE (EXT-X-MEDIA)
data-rend-language = Language
data-rend-language-tip = Rendition LANGUAGE (EXT-X-MEDIA)
data-pid = PID
data-pid-tip = PID of the picture’s elementary stream
data-pts = PTS
data-pts-tip = Presentation Time Stamp of the stream, 90 kHz (ISO/IEC 13818-1 §2.4.3.7)
data-pts-estimated = { $value } (estimated, absent from the stream)
data-pts-deduced = { $value } (estimated)
data-pts-unknown = unknown
data-dts = DTS
data-dts-tip = Decoding Time Stamp of the stream, 90 kHz; “—” when not transmitted
data-pts-delta = PTS − PTS0
data-pts-delta-tip = Presentation time relative to the stream’s first known PTS
data-packet = Packet number
data-packet-tip = Number of the TS packet carrying the start of the picture’s PES
data-offset = Offset
data-offset-tip = Offset of that packet’s sync byte (0x47)
data-timing-arrival = Arrival
data-timing-arrival-tip = Arrival of the last byte of the picture, in 90 kHz and in seconds, from the start of the file. An MP4 has no arrival.
data-timing-dts = DTS
data-timing-dts-tip = Instant set to decode the picture, on the same time base as the arrival: continuous, it never wraps, so it may differ from the value written in the stream
data-timing-dts-derived = { $v } · same as the PTS
data-timing-pts = PTS
data-timing-pts-tip = Instant set to display the picture, on the same time base as the arrival: continuous, it never wraps, so it may differ from the value written in the stream
data-timing-margin = Margin
data-timing-margin-tip = Time between the full arrival of the picture and its decoding. Below zero, the picture arrives too late, except within 0.012 ms: this is the accuracy allowed for timestamps.
data-timing-unjudged = { $v } · not judged: { $why }
data-timing-pes = PES offset
data-timing-pes-tip = Offset in the file (in bytes) of the start of the PES that carries the picture
data-timing-size = Size
data-timing-size-tip = Size of the picture in the stream
data-timing-delay = Delay in EB
data-timing-delay-tip = Time spent by the picture in the EB buffer of the decoder, before its decoding. Missing without an EB buffer (MP4), until the buffer check is finished, for the pictures that entered before the start of the curve, and for a picture that is not in EB yet when it is to be decoded (the Timing tab then lists its defect).
data-offset-hex = Offset (hex)
data-offset-hex-tip = Same offset in hexadecimal
data-track-audio = Audio
data-track-subtitles = Subtitles
data-track-teletext = Teletext
data-track-scte35 = SCTE-35
data-track-video_other = Other video
data-track-data = Data
data-rule-overlap-tip = Frames covering part of the picture’s duration (stream PTS)
data-rule-last_at_or_before-tip = Last unit whose PTS is before or equal to the picture’s
data-rule-starts_in-tip = Units arriving during the picture’s duration (arrival time)
data-units-audio_frame = { $n ->
    [one] { $n } frame
   *[other] { $n } frames
}
data-units-pes = { $n } PES
data-units-section = { $n ->
    [one] { $n } section
   *[other] { $n } sections
}
data-unit-arrival = arrival { $time }
data-unit-raw = t { $time }
data-unit-derived = PTS { $time } (derived)
data-unplaced = { $n } without time
data-align-complete = complete
data-align-partial = list may be incomplete
data-align-near = near a discontinuity, up to { $n } units not aligned
data-captions = CEA-608/708
data-captions-tip = Closed captions in the picture’s user data
data-captions-value = present
data-no-tracks = No other track in the picture’s program.
data-tracks-start-lost = { $why ->
    [capture_start] The file starts in the middle of this picture, and its time was not read: no unit of the other tracks is attached to it.
    [before_pmt] The start of this picture is before the table (PMT) that declares the video, and its time was not read: no unit of the other tracks is attached to it.
    [nothing] This picture is lost, and its time was not read: no unit of the other tracks is attached to it.
   *[other] The start of this picture is lost, and its time was not read: no unit of the other tracks is attached to it.
}

## Report (Report.dc.html)
report-title = Report
report-table = Report messages
report-quick = Quick filters
report-chip-error = errors
report-chip-warning = warnings
report-chip-info = info
report-chip-error-tip = Show errors only (click again to show all)
report-chip-warning-tip = Show warnings only (click again to show all)
report-chip-info-tip = Show information only (click again to show all)
report-all = All
report-family = Family
report-family-tip = Filter by message family
report-family-file = File
report-family-transport = Transport
report-family-video = Video
report-family-decode = Decoding
report-family-tr101290 = TR 101 290
report-family-syntax = Syntax
report-family-hls = HLS
report-family-mp4 = MP4
report-sub-mp4-structure = Structure
report-sub-mp4-samples = Samples
report-sub-mp4-fragments = Fragments
report-sub-mp4-cmaf = CMAF
report-sub-mp4-declared = Declared vs measured
report-family-dash = DASH
report-sub-dash-mpd = MPD
report-sub-dash-period = Period
report-sub-dash-addressing = Addressing
report-sub-dash-segmenttimeline = SegmentTimeline
report-sub-dash-profile = Profile
report-sub-dash-reachability = Reachability
report-sub-dash-alignment = Alignment
report-sub-dash-declared = Declared
report-sub-dash-events = Events
report-sub-dash-protection = Protection
report-sub-dash-live = Live
report-subfamily = Subfamily
report-subfamily-tip = Filter by subfamily, exact name (for example p1, continuity, h264)
report-search = Search descriptions
report-search-tip = Words matched at word start, all required, accents ignored
report-group = Group repeats
report-group-tip = Group identical repeated messages (same message, same PID)
report-export = Export
report-export-tip = Export the filtered report as CSV or text
report-collapse = Collapse
report-collapse-tip = Collapse the report
report-col-type = Type
report-col-type-tip = Message severity: error, warning or information
report-col-family = Family
report-col-family-tip = Message family: TR 101 290, transport, syntax…
report-col-sub = Subfamily
report-col-sub-tip = Message subfamily: TR 101 290 priority, continuity, tracks, codec…
report-col-frame = Picture
report-col-frame-tip = Presentation index of the picture concerned
report-col-offset = Position
report-col-offset-tip = Byte position in the file
report-col-description = Description
report-col-description-tip = Engine message; double-click: go to the picture concerned
report-row-tip = Double-click or Enter: go to the picture concerned
# Tooltip of a report row on hover: full description, then report-row-tip.
report-row-hover-tip = { $description } — { $hint }
report-type-error = Error
report-type-warning = Warning
report-type-info = Info
report-total = { $n ->
    [one] { $count } message
   *[other] { $count } messages
}
report-groups = { $n ->
    [one] { $count } group
   *[other] { $count } groups
}
report-muted = { $count } muted
report-running = analysis running
report-groups-truncated = First { $count } groups only
report-groups-truncated-tip = Further groups are not listed: untick “Group repeats” to see every message.
report-group-count = × { $count }
report-arrival-estimated-tip = Arrival time estimated from the PCRs
report-group-expand = Expand group
report-group-collapse = Collapse group
report-group-expand-tip = Show the messages of the group (→)
report-group-collapse-tip = Hide the messages of the group (←)
report-group-muted = { $id }: { $count } muted occurrences
report-row-loading = Loading…
report-read-failed = Report partly read: { $reason }
report-no-file = No file open
report-no-file-body = Open a file: its analysis messages show here.
report-empty = No message
report-empty-body = No message recorded for this file.
report-empty-filtered = No message matches the filters
report-empty-filtered-body = Change the filters or the search.
report-empty-filtered-muted-body = { $n ->
    [one] { $count } muted occurrence, whatever its severity, is counted but not listed.
   *[other] { $count } muted occurrences, all severities together, are counted but not listed.
}
report-empty-muted = { $n ->
    [one] { $count } muted occurrence
   *[other] { $count } muted occurrences
}
report-empty-muted-body = They are counted but not listed: past the mute threshold of the settings, further occurrences of the same message are no longer recorded.
report-empty-running = No message yet
report-empty-running-body = Analysis running: messages arrive as the analysis proceeds.

## Report export (dialog)
export-dlg-title = Export the report
export-dlg-scope = { $n ->
    [one] { $count } message, report filters applied
   *[other] { $count } messages, report filters applied
}
export-dlg-nothing = No message to export with the report filters.
export-dlg-partial = Analysis running: the export will only hold the messages recorded so far.
export-dlg-partial-view = Transport analysis running: the export will only hold what has been measured so far.
export-dlg-path = File
export-dlg-path-tip = Absolute path of the file to write; folder entries are suggested while typing
export-dlg-default-name = { $stem }-report
export-dlg-format = Format
export-dlg-format-csv = CSV (machine format)
export-dlg-format-csv-tip = Decimal point, UTF-8, identical in every language
export-dlg-format-text = Readable text
export-dlg-format-text-tip = Report columns as text, in the interface language
export-dlg-start = Export
export-dlg-start-tip = Write the file (replaced if it exists)
export-dlg-running = Exporting…
export-dlg-percent = { $percent }%
export-dlg-done = Report exported: { $path }
export-dlg-cancelled = Export cancelled: the file was not written.
export-dlg-cancelling = Cancellation requested. The export stops as soon as the disk or the network responds, and this dialog can be closed.
export-dlg-cancel-failed = Cancellation not confirmed, the export may continue: { $reason }
export-dlg-failed = Export failed: { $reason }
export-dlg-path-empty = Enter the file path.
export-dlg-path-relative = Enter an absolute path (starting with /).
export-dlg-cancel-tip = Stop the running export
export-dlg-close-tip = Close this dialog
export-menu-view = { $view } view…
export-menu-view-tip = Export the content of the { $view } view as it shows it
export-menu-structure = File structure…
export-menu-structure-tip = Export the structure tree of the file (one node per line)
export-menu-frame = Frame data…
export-menu-frame-tip = Export the data of the current frame (Data panel)
export-dlg-view-title = Export the content of a view
export-dlg-view-structure = File structure
export-dlg-view-syntax = Syntax of frame { $pres } (decode order { $decode })
export-dlg-view-frame = Data of frame { $pres } (decode order { $decode })
export-dlg-view-transport-all = TR 101 290 summary, all PIDs
export-dlg-view-transport = TR 101 290 summary, PID { $pids }
export-dlg-view-bitrates = Bitrates per PID, { $ms } ms window
export-dlg-view-timing = Timing, one row per picture, from { $from } to { $to }
export-dlg-view-timing-all = Timing, one row per picture, whole file
export-dlg-view-timing-text = Timing, all the defects of the video, with their possible fixes
export-dlg-timing-none = Buffers not checked: their columns will stay empty. Run their check in the Timing tab to fill them.
export-dlg-timing-index = Buffers not checked: indexing stopped before the end. Their columns will stay empty. Reopen the content to index it in full.
export-dlg-timing-impossible = Buffers not checked: this content does not allow it. Their columns will stay empty.
export-dlg-timing-part = Buffer check stopped at { $percent }%: their columns will stay empty beyond that. Run it again in the Timing tab to fill them.
export-dlg-timing-stale = The file was rewritten since it was opened: its pictures can no longer be read, so the CSV export will fail. Open it again to analyse it.
export-dlg-timing-wait = Buffer check running: the export will wait for its end to fill their columns.
export-dlg-view-done = View exported: { $path }
export-dlg-view-syntax-wait = Syntax of frame { $pres } (reading the decode order…)
export-dlg-view-frame-wait = Data of frame { $pres } (reading the decode order…)
export-dlg-frame-wait-tip = Inactive until the decode order of the frame is read
export-dlg-frame-failed = Decode order of frame { $pres } unreadable: { $reason }
export-dlg-frame-missing = Frame { $pres } missing from the index: nothing to export.
export-dlg-name-structure = { $stem }-tree
export-dlg-name-syntax = { $stem }-syntax
export-dlg-name-frame = { $stem }-frame-data
export-dlg-name-transport = { $stem }-tr-summary
export-dlg-name-bitrates = { $stem }-bitrates
export-dlg-name-timing = { $stem }-timing
export-dlg-diag-title = Export a diagnostic
export-dlg-diag-frame-ts = Frame { $pres }: the TS packets around its position and the nearby index entries will be described, as well as the start of the file.
export-dlg-diag-frame-index = Frame { $pres }: its index entry and those of nearby frames will be described, as well as the start of the file.
export-dlg-diag-start-ts = No frame chosen: only the TS packets and the index at the start of the file will be described.
export-dlg-diag-start-index = No frame chosen: only the index at the start of the file will be described.
export-dlg-diag-none = No frame chosen.
export-dlg-diag-unopened = Source not open. Its first packets will be described only if it is a local TS file that the application can read.
export-dlg-diag-content-ts = Contents: versions, system, decoding mode, tracks, TS packet headers, frame index, report messages, log.
export-dlg-diag-content-index = Contents: versions, system, decoding mode, tracks, frame index, report messages, log.
export-dlg-diag-content-unopened = Contents: versions, system, decoding mode, state of the opening (with its error if it failed), log.
export-dlg-diag-name-home = The intended folder could not be read in full. A free name in the home folder is proposed instead.
export-dlg-diag-name-unchecked = Could not check whether this name is free. A file with the same name would be replaced.
export-dlg-diag-absent = Left out: images, sound, subtitle text, packet contents, raw text of FFmpeg errors and real names. Files, folders, servers and services get made-up names, in French in every language (dossier-1 for a folder, hote-1 for a server).
export-dlg-diag-sent = Nothing is sent: the application only writes this file. Read it through before passing it on.
export-dlg-diag-naming-tip = Inactive while a free file name is searched for in this folder
export-dlg-diag-done = Diagnostic exported: { $path }

## Structure tree (StructureTree.dc.html)
tree-title = Structure
tree-label = Structure tree
tree-tip = Arrows to browse, Enter to select a stream, ← and → to collapse or expand
tree-hide = Hide
tree-hide-tip = Collapse the Structure panel to an icon rail
tree-show-tip = Expand the Structure panel
tree-col-hier = Hierarchy
tree-col-hier-tip = Container → PSI/SI tables → programs → elementary streams
tree-col-pid-tip = Packet Identifier, hexadecimal then decimal (ISO/IEC 13818-1 §2.4.3.2)
tree-pcr-tip = This stream carries the program PCR (PCR_PID in the PMT)
tree-pcr-pmt-tip = This program’s PCR is carried on its PMT PID (PCR_PID = PMT PID)
tree-ts-info = TSID { $tsid } · { $size }-byte packets
tree-ts-info-no-id = { $size }-byte packets
tree-indexing = Indexing… { $percent }%
tree-pat-info = { $n ->
    [one] { $count } program
   *[other] { $count } programs
}
tree-program = Program { $number }
tree-program-service = Program { $number } “{ $service }”
tree-program-info = PMT · PCR_PID { $pcr } · { $streams }
tree-program-info-shared = PMT · PCR_PID { $pcr }, a stream of program { $program } · { $streams }
tree-program-info-no-pcr = PMT · no PCR · { $streams }
tree-kind-video = Video
tree-kind-audio = Audio
tree-kind-subtitles = Subtitles
tree-kind-teletext = Teletext
tree-kind-data = Data
tree-stream-video = { $codec } video
tree-stream-audio = { $codec } audio
# MPEG audio: the codec name already says "audio" ("MPEG audio audio" otherwise).
tree-stream-audio-mpeg = MPEG audio
tree-not-analysed = not analyzed
tree-manifest = Manifest
tree-variant = Variant { $number }
tree-manifest-named = { $format } · { $name }
tree-rendition-audio = Audio
tree-rendition-video = Video
tree-rendition-subtitles = Subtitles
tree-rendition-closed_captions = Closed captions
tree-rendition-lang = { $kind } { $language }
tree-rendition-m9 = audio analysis with M9
tree-live = live
tree-live-badge = LIVE
tree-encrypted = Encrypted
tree-encrypted-tip = Encrypted content: pictures indexed and browsable, never decoded
tree-analyze-variant = Analyze this variant
tree-analyze-variant-tip = Index this variant and show it in the views (replaces the analyzed variant)
tree-analyze-cancel = Cancel
tree-analyze-cancel-tip = Give up waiting and go back to the manifest
tree-cancel-failed = Could not go back to the previous analysis: { $reason }
tree-variant-pending = Analysis waiting for the segments to be reconstructed…
tree-variant-pending-tip = Analysis requested: it starts once the reconstruction of this variant’s segments is done
tree-variant-analyzed-tip = Analyzed variant
tree-variant-error = Playlist unreachable: { $reason }
tree-variant-error-tip = Variant playlist unreachable: { $reason }
tree-rendition-error-tip = Rendition playlist unreachable: { $reason }
tree-variant-failed = Analysis refused: { $reason }
tree-variant-failed-tip = Variant analysis refused: { $reason }
tree-variant-listed = { $listed } listed
tree-variant-reconstructed = { $reconstructed } reconstructed
tree-variant-listed-reconstructed = { $listed } listed + { $reconstructed } reconstructed
tree-variant-listed-reconstructed-count = { $listed } listed + { $n ->
    [one] { $count } segment reconstructed
   *[other] { $count } segments reconstructed
}
tree-reconstruct = Reconstruct unlisted segments
tree-reconstruct-tip = Look on the server for this VOD’s segments missing from the playlist, then analyze the variant with them (Settings › OTT)
tree-reconstruct-cancel-tip = Give up the reconstruction and go back to the previous analysis
tree-reconstruct-pending = Reconstructing unlisted segments…
tree-reconstruct-pending-tip = Reconstruction requested: the variant is analyzed with the segments found once the search is done
tree-segments-reconstructed = { $n ->
    [one] { $count } segment reconstructed
   *[other] { $count } segments reconstructed
}
tree-footer-variants = { $n ->
    [one] { $count } variant
   *[other] { $count } variants
}
tree-footer-renditions = { $n ->
    [one] { $count } rendition
   *[other] { $count } renditions
}
tree-raw-es = { $codec } elementary stream
tree-bmff-fragment = Fragment · { $name }
tree-bmff-no-init = fMP4 / CMAF · no initialization segment
tree-bmff-fragments = { $n ->
    [one] { $count } fragment
   *[other] { $count } fragments
}
tree-bmff-not-fragmented = not fragmented
tree-bmff-movie-info = mvhd · { $tracks } · duration { $duration }
tree-track-kind-video = video
tree-track-kind-audio = audio
tree-track-kind-subtitles = subtitles
tree-track-kind-teletext = teletext
tree-track-kind-scte35 = SCTE-35
tree-track-kind-data = data
tree-track-id-tip = track_ID (tkhd)
tree-track-samples = { $n ->
    [one] { $count } sample
   *[other] { $count } samples
}
tree-footer-tracks = { $n ->
    [one] { $count } track
   *[other] { $count } tracks
}
tree-count-tip = Messages: errors ●, warnings ▲
tree-video-info = { $width } × { $height } · { $fps } fps · { $profile }
tree-video-info-no-rate = { $width } × { $height } · { $profile }
tree-video-loading = Reading the format…
tree-video-failed = Format unavailable
tree-video-failed-tip = Could not read the sequence: { $reason }
tree-pcr-row = PCR PID
tree-pcr-row-info = PID dedicated to the PCR, no elementary stream
tree-pcr-row-tip = PID carrying the PCR (PCR_PID of the PMT) with no elementary stream; its messages count in the program state
tree-tip-ok = No messages
tree-tip-pending = Indexing in progress: provisional state
tree-tip-partial = Incomplete local copy, a part is not judged
tree-tip-errors = { $n ->
    [one] { $count } error
   *[other] { $count } errors
}
tree-tip-warnings = { $n ->
    [one] { $count } warning
   *[other] { $count } warnings
}
tree-tip-indicator = TR 101 290 indicator failing on this node or its descendants
tree-tip-agg = Aggregated state of child nodes: { $summary }
tree-tip-na = Stream type recognized; detailed analysis not supported in this version
tree-footer-programs = { $n ->
    [one] { $count } program
   *[other] { $count } programs
}
tree-footer-streams = { $n ->
    [one] { $count } elementary stream
   *[other] { $count } elementary streams
}
tree-footer-tables = { $n ->
    [one] { $count } table
   *[other] { $count } tables
}
tree-search-note = Node states ignore the report search
tree-search-note-tip = LEDs count every message, without the report full-text search
tts-notice = TTS: timing analyses (PCR, buffers) not guaranteed
tts-notice-tip = The packets of this file carry a 4-byte timestamp: the timing analyses specific to TS (PCR, buffers) may not be reliable
tree-empty = No file open
tree-empty-body = The file tree appears here once it is opened.
tree-rail-label = File streams
tree-rail-item-tip = { $label } · { $pid } — { $state }

## Syntax view (SyntaxView.dc.html)
syntax-toolbar = Syntax view tools
syntax-base = Base
syntax-base-tip = Show values in decimal or hexadecimal; the interpretation does not change
syntax-base-dec = Dec.
syntax-base-hex = Hex.
syntax-search = Search an element
syntax-search-tip = Search a syntax element by name in the raw view (Enter or F3: next)
syntax-search-none = none
syntax-expand = Expand all
syntax-expand-tip = Expand every node of the raw view
syntax-collapse = Collapse all
syntax-collapse-tip = Collapse every node of the raw view
syntax-hex = Hexadecimal view
syntax-hex-tip = Show the bytes of the selected element's unit
syntax-next-fault = Next fault
syntax-next-fault-tip = Go to the next element in fault (rule violated) in the raw view
syntax-legend = Length and offset in bits · offset from the start of the unit
syntax-check-tip = Syntax check of the whole file: its faults are added to the report (Syntax family)
syntax-check-run = Check syntax
syntax-check-rerun = Run the check again
syntax-check-running = Syntax check running
syntax-check-progress = Syntax check: { $percent }%
syntax-check-done = Syntax check done
syntax-check-cancelled = Syntax check cancelled
syntax-check-failed = Syntax check failed
syntax-empty = No current picture
syntax-empty-body = Open a video file: the syntax of the current picture is shown here.
frame-not-indexed = Frame { $n } not indexed yet
frame-index-stopped = Frame { $n } not indexed
frame-index-stopped-body = Indexing stopped (cancelled or failed) before this frame: it will not be indexed in this session.
data-not-indexed-body = Its data shows as soon as indexing reaches it.
syntax-not-indexed-body = Its syntax shows as soon as indexing reaches it.
syntax-params-title = Active parameter sets
syntax-au-title = Current access unit
syntax-no-params = no active set
syntax-au-sub = Picture { $pres } (dec. { $decode })
syntax-au-units = { $n ->
    [one] { $count } unit
   *[other] { $count } units
}
syntax-unit-bytes = { $n ->
    [one] { $count } byte
   *[other] { $count } bytes
}
syntax-unit-at = byte { $offset }
syntax-unit-at-unknown = byte —
syntax-unit-emulation = { $n ->
    [one] { $count } emulation byte
   *[other] { $count } emulation bytes
}
syntax-end-cut = cut at the read limit
syntax-end-truncated = truncated
syntax-end-unreadable = unreadable past a faulty field
syntax-capped = bounded tree
syntax-omitted = { $n ->
    [one] { $count } following unit not detailed (beyond the first { $max })
   *[other] { $count } following units not detailed (beyond the first { $max })
}
syntax-not-interpretable = Picture not interpretable: parameter set of its first slice missing or unreadable
syntax-damaged = Bytes of the picture were lost: its syntax may be affected
syntax-units-unknown = Position of the units in the picture carrying the set unknown: offsets not shown.
syntax-set-tip = Set carried by picture { $frame } (decoding order), access unit at byte { $offset } of the file
syntax-set-not-in-au = Set missing from the bytes of the picture carrying it: bytes not available
syntax-unit-tip = Unit at byte { $offset } of the access unit (after its start code)
syntax-row-hint = Click: select · Double-click or Enter: expand
syntax-col-el = Element
syntax-col-el-tip = Syntax element of the standard (structure or field), in the order it is read from the stream
syntax-col-val = Value
syntax-col-val-tip = Value read from the stream, in decimal or hexadecimal (choice of base)
syntax-col-len = Length
syntax-col-len-tip = Length in bits
syntax-col-off = Offset
syntax-col-off-tip = Offset in bits from the start of the unit (without its emulation bytes)
syntax-col-int = Interpretation
syntax-col-int-tip = Meaning of the value according to the standard (name, unit, violated rule)
syntax-tree-tip = Arrows: browse · Right and left: expand and collapse
syntax-field-tip = Syntax element of the standard
syntax-group-tip = Syntax structure of the standard
syntax-capped-tip = Rest of the unit not detailed: the tree reached its node limit
hex-title = Hexadecimal view
hex-legend = Struck-out bytes: emulation (00 00 03)
hex-selection = { $name } · bits { $first } to { $last } · bytes { $from }–{ $to } highlighted
hex-selection-empty = { $name } · no bit
hex-bits-label = Bits of the selected element
hex-bits-too-long = Element over { $count } bytes: bits detailed for { $max } bytes at most
hex-grid-label = Bytes of the unit
hex-grid-tip = Arrows: browse the bytes · Enter: select the first element starting in the byte
hex-active = Byte { $addr }: { $value } ({ $bits })
hex-active-emulation = Byte { $addr }: { $value } ({ $bits }), emulation byte
hex-pick = Select an element to show its bytes.
hex-short = { $n ->
    [one] Received bytes are shorter than the unit: { $shown } of { $total } bytes shown, { $count } byte missing.
   *[other] Received bytes are shorter than the unit: { $shown } of { $total } bytes shown, { $count } bytes missing.
}

## Vue Transport (TransportView.dc.html)
tr-toolbar = Transport view tools
tr-seg-label = Segment
tr-seg-prev = Previous segment
tr-seg-prev-tip = Previous segment: its first picture (Page Up)
tr-seg-next = Next segment
tr-seg-next-tip = Next segment: its first picture (Page Down)
tr-seg-none = { $dir ->
    [1] No next segment with an indexed picture
   *[other] No previous segment with an indexed picture
}
tr-seg-index = Index
tr-seg-index-tip = Rank of the current picture’s segment in the variant, out of the number of segments
tr-seg-of = { $index } of { $total }
tr-seg-first = First picture
tr-seg-first-tip = First indexed picture of the segment (decoding order)
tr-seg-start = Start
tr-seg-start-tip = Segment start within the variant
tr-seg-duration = Duration
tr-seg-duration-tip = Declared EXTINF duration
tr-seg-duration-measured-tip = Duration measured on PTS (reconstructed segment)
tr-seg-origin-listed-tip = Segment origin: listed in the manifest
tr-seg-origin-reconstructed-tip = Segment origin: reconstructed (found on the server, outside the manifest)
tr-seg-copy = Copy the URL of segment { $uri }
tr-seg-copy-tip = Copy the segment’s full URL, credentials included
tr-pid = PID
tr-pid-tip = Limit indicators to one PID
tr-program = Program
tr-program-tip = Limit indicators to the PIDs of one program (PMT, streams, PCR)
tr-program-option = Program { $program }
tr-all = All
tr-no-file = No file ready

## Transport view of an MP4 (M8b, TransportView.dc.html)
transport-na-state = No TR 101 290 analysis: ISO BMFF container
transport-na-title = TR 101 290 does not apply to this container
transport-na-mp4 = TR 101 290 indicators apply to MPEG-2 TS. This file is an MP4 container (ISO/IEC 14496-12): here is a summary of its tracks instead.
transport-na-fragmented = This variant’s segments are fragmented MP4 (CMAF): TR 101 290 does not apply. Here is a summary of tracks and fragments.
transport-mp4-tracks = Tracks
transport-mp4-col-id-tip = track_ID (tkhd)
transport-mp4-col-kind = Type
transport-mp4-col-kind-tip = Nature of the track (handler_type of hdlr)
transport-mp4-col-codec = Codec
transport-mp4-col-codec-tip = Sample entry type (stsd)
transport-mp4-col-duration = Duration
transport-mp4-col-duration-tip = Duration of the track samples
transport-mp4-col-samples = Samples
transport-mp4-col-samples-tip = Number of indexed samples of the track
transport-mp4-col-rate = Average bitrate
transport-mp4-col-rate-tip = Sample bytes over the track duration
transport-mp4-untracked = { $trafs } traf outside the declared tracks: { $samples }, { $size }
transport-mp4-fragments = Fragments
transport-mp4-fragments-tip = moof + mdat pairs
transport-mp4-fragmentation = Fragmentation
transport-mp4-fragmentation-tip = A file is fragmented when it has moof boxes (mvex in moov)
transport-mp4-fragmentation-none = none (moov + mdat)
transport-mp4-durations = Durations
transport-mp4-durations-tip = Shortest and longest fragment duration (trun)
transport-mp4-sidx-tip = Segment index (sidx)
transport-mp4-present = present
transport-mp4-absent = absent
transport-mp4-col-timescale-tip = Time units per second of the track (mdhd)
transport-mp4-structure = Structure
transport-mp4-moov-start = start of file
transport-mp4-moov-end = end of file
transport-mp4-moov-tip = Offset { $offset }. At the end of the file (after the mdat), progressive playback waits for the whole download
transport-mp4-moov-tip-none = No moov in the file
transport-mp4-mdat-tip = { $n ->
    [one] { $count } mdat box, total size
   *[other] { $count } mdat boxes, total size
}
transport-mp4-edits = { $n ->
    [one] { $count } entry
   *[other] { $count } entries
}
transport-mp4-edits-tip = Edit list entries (edts / elst) of each track
transport-mp4-tfdt-ok = continuous
transport-mp4-tfdt-gaps = { $n ->
    [one] { $count } discontinuity
   *[other] { $count } discontinuities
}
transport-mp4-tfdt-tip = baseMediaDecodeTime: gaps or overlaps between fragments of a track
transport-mp4-events-tip = Events found (emsg, emib)
tr-state-none = No TR 101 290 analysis started
tr-none-body = The TR 101 290 analysis and the bitrates take one pass over the file, in the background.
tr-state-waiting = Analysis waiting (end of indexing or pass in progress)
tr-state-running = Analysis in progress · { $percent } % · partial results
tr-state-complete = Analysis complete · { $size }
tr-state-cancelled = Analysis stopped · { $percent } % · partial results
tr-state-failed = Analysis failed · { $percent } % · partial results
tr-state-unreadable = Analysis state unknown: reading the dashboard again failed
tr-outdated = TR 101 290 settings have changed: these results come from the previous ones. Running the analysis again downloads the content again, so it waits for your request.
tr-outdated-running = TR 101 290 settings have changed: this analysis uses the previous ones. Running it again downloads the content again, so it waits for your request.
tr-stop = Stop
tr-stop-tip = Stop the TR 101 290 analysis — partial results stay visible
tr-rerun = Run again
tr-rerun-tip = Run the analysis again with current settings (thresholds, enabled tests)
tr-run = Run the analysis
tr-run-tip = Run the TR 101 290 analysis and the bitrates (one pass over the file, in the background)
tr-grid = TR 101 290 indicators
tr-grid-tip = Arrows: change indicator; Enter: go to the first occurrence; Shift+Enter: to the last
tr-p1 = Priority 1
tr-p2 = Priority 2
tr-p1-tip = Priority 1 indicators (TR 101 290 §5.2.1): necessary for decodability
tr-p2-tip = Priority 2 indicators (TR 101 290 §5.2.2): recommended for continuous monitoring
tr-col-occ = Occurrences
tr-col-occ-tip = Occurrences found by the current analysis (warnings included)
tr-col-first = First
tr-col-first-tip = Click to jump to the picture concerned
tr-col-last = Last
tr-col-last-tip = Arrival time of the last occurrence
tr-col-dist = Distribution
tr-col-dist-tip = Occurrences along the file (in bytes); grey: not analyzed yet
tr-kpi-p1-tip = Summary of priority 1 indicators (essential for decoding)
tr-kpi-p2-tip = Summary of priority 2 indicators (monitoring recommended)
tr-kpi-clean = No fault found
tr-kpi-errors = { $count ->
    [one] { $count } error
   *[other] { $count } errors
}
tr-kpi-warnings = { $count ->
    [one] { $count } warning
   *[other] { $count } warnings
}
tr-kpi-occ = { $count ->
    [one] 1 occurrence
   *[other] { $total } occurrences
}
tr-kpi-none = —
tr-kpi-progress = File analyzed
tr-kpi-progress-tip = Share of the file read by the TR 101 290 analysis
tr-kpi-progress-sub = { $done } of { $total }
tr-ind-pending = Not evaluated yet
tr-ind-correct = Correct
tr-ind-not-evaluable = Not evaluable
tr-ind-warning = Warning
tr-ind-error = Error
tr-ind-disabled = Disabled (settings)
tr-ind-none = Not applicable
tr-ind-none-filtered = Not applicable to the chosen PIDs
tr-ind-pending-final = Insufficient data (never evaluated on the analyzed part)
tr-at-packet = packet { $packet }
tr-jump-tip = Packet { $packet } · position { $offset } · picture { $frame } — click to go to this picture
tr-jump-none-tip = Packet { $packet } · position { $offset } · no picture located
tr-hist = { $count ->
    [one] Distribution: 1 occurrence
   *[other] Distribution: { $total } occurrences
}
tr-pcr = PCR information
tr-pcr-pid = PCR PID
tr-pcr-pid-tip = PID carrying the PCR of a program (PMT)
tr-pcr-table-tip = Per group of 100 ms arrival slices: mean bitrate (slope over the last minute), extreme deviations from that line, PCRs checked
tr-pcr-col-time = Start
tr-pcr-col-time-tip = Arrival time of the start of the slice group
tr-pcr-col-rate = Mean bitrate
tr-pcr-col-rate-tip = Multiplex bitrate derived from the PCRs (slope over the last minute)
tr-pcr-col-dev-min = Min. deviation
tr-pcr-col-dev-min-tip = Largest negative deviation of a PCR from the bitrate line
tr-pcr-col-dev-max = Max. deviation
tr-pcr-col-dev-max-tip = Largest positive deviation of a PCR from the bitrate line
tr-pcr-col-pcrs = PCRs checked
tr-pcr-col-pcrs-tip = Number of PCRs checked in the slice group
tr-pcr-pending = No PCR checked yet
tr-pcr-none = No PCR checked on this PID

## Proposition des analyses (bandeau, à l'arrivée de analysis_available)
analysis-banner = File analyses
analysis-banner-software = Software decoding: analyses are not started automatically, to keep navigation smooth.
analysis-banner-on-demand = Analyses run on demand (settings).
analysis-banner-hw-off = Hardware decoding disabled (settings): analyses are not started automatically.
analysis-banner-generic = The analyses of this file were not started automatically.
analysis-banner-failed = The state of the analyses could not be read ({ $reason }): nothing is proposed, so as not to restart an analysis already running.
analysis-reread-tip = Read the state of the file analyses again
analysis-banner-kinds = To run: { $kinds }
analysis-kind-tr101290 = TR 101 290
analysis-kind-bitrate = bitrates
analysis-kind-syntax = syntax and video conformance
analysis-kind-timing = timing
analysis-kind-buffers = buffers
analysis-list-separator = { ", " }
analysis-launch = Run
analysis-launch-tip = Run these analyses now, in the background
analysis-later = Later
analysis-later-tip = Hide this proposal: analyses can also be started from the Transport and Syntax views

## Bitrate view (BitrateView.dc.html)
br-toolbar = Bitrate view tools
br-mode = Display
br-mode-stacked = Stacked
br-mode-stacked-tip = Stacked series: the sum is the multiplex bitrate
br-mode-overlaid = Overlaid
br-mode-overlaid-tip = Overlaid series, each from zero
br-window = Window
br-window-tip = Sliding window of the table's minimum and maximum bitrates: 100 ms or 1 s (bitrates are measured in 100 ms slices)
br-window-option = { $ms ->
    [1000] 1 s
   *[other] { $ms } ms
}
br-total = Multiplex total
br-total-tip = Multiplex bitrate at each point, as measured by the engine
br-pid-tip = { $pid } · { $type }
br-chart-stacked = Bitrate per PID over time, stacked series, and multiplex bitrate
br-chart-overlaid = Bitrate per PID over time, overlaid series, and multiplex bitrate
br-chart-tip = Clicking the graph goes to the frame at that time; left and right arrows: previous or next point; Enter: go to the point's frame
br-point = { $time } · total { $total }
br-point-frame = frame { $frame }
br-point-no-frame = no located frame
br-point-pid = { $pid } { $rate }
br-no-frame = No frame located at that time
br-reduced = Series reduced to { $points } points: each point groups up to { $slices } 100 ms slices
br-reduced-tip = The engine returns at most { $max } points; a point gives the mean bitrate of its slices
br-mean-rate-tip = Mean multiplex bitrate over the analyzed file
br-table = Bitrates per PID
br-col-pid = PID
br-col-pid-tip = Measured PID (hexadecimal)
br-col-type = Type
br-col-type-tip = Nature of the PID from the stream structure
br-col-min = Min (Mbit/s)
br-col-min-tip = Minimum bitrate over the sliding window
br-col-avg = Average
br-col-avg-tip = Average bitrate: the PID's packet share × the multiplex bitrate
br-col-max = Max
br-col-max-tip = Maximum bitrate over the sliding window
br-col-share = Share of multiplex
br-col-share-tip = Share of the PID's packets in the multiplex
br-total-row = Multiplex total
br-type-pmt = PMT · program { $program }
br-type-null = Stuffing (null packets)
br-type-other = PID not in the structure
br-no-file = No file ready
br-state-none = No bitrate analysis started
br-none-body = Bitrates are measured in one pass over the file, in the background.
br-state-unreadable = Analysis state unknown: reading the bitrates again failed
br-run = Run the bitrate analysis
br-run-tip = Run the bitrate analysis (one pass over the file, in the background)
br-busy-tip = A transport analysis is running: bitrates can be run once it is over
br-stop-tip = Stop the transport pass, which only measures bitrates — partial results stay on screen
br-rerun-tip = Run the bitrate analysis again, alone: a finished TR 101 290 analysis and its results stay
br-no-time = No PCR: bitrates in bit/s unknown, packet shares only
br-series-waiting = No slice measured yet
br-series-empty = No timed slice: the graph is empty
br-stop-both-tip = Stop the transport pass: the bitrate analysis and the TR 101 290 analysis it also runs both stop — partial results stay on screen
br-stop-unknown-tip = Stop the transport pass: all its analyses stop (bitrates, and TR 101 290 if it was run with them) — partial results stay on screen
br-point-pending = frame not known yet (position not indexed yet)
br-frame-pending = Position not indexed yet: the frame at that time will be known once indexing reaches it

## Barre d'état (StatusBar.dc.html) et journal du moteur
status-no-file = No file open
status-encrypted = Encrypted
status-encrypted-tip = Encrypted content: pictures indexed and browsable, never decoded
status-cert-ignored = Certificate ignored
status-cert-ignored-tip = { $n ->
    [one] Host opened despite a certificate error (“Ignore certificate errors”, Settings › Network): { $hosts }
   *[other] Hosts opened despite a certificate error (“Ignore certificate errors”, Settings › Network): { $hosts }
}
status-file-tip = Open file: { $path }
status-host-tip = Network source host
status-host-unsized-tip = Network source host; total size unknown
status-size-tip = { $bytes } bytes
status-format-packet = { $size } B
status-format-programs = { $n ->
    [one] { $count } program
   *[other] { $count } programs
}
status-format-ts-tip = Detected container, packet size and number of programs (PAT). Arrival time: { $arrival ->
   *[estimated] estimated from the PCRs
}
status-format-es-tip = Raw elementary stream: detected format
status-format-fragment = lone fragment
status-format-mp4-tip = ISO BMFF file: form decided after reading the movie (moov)
status-index = Indexing { $percent }%
status-index-detail = { $done } / { $total }
status-index-tip = File indexing in progress: the part already indexed is usable
status-index-cancel = Cancel
status-index-cancel-tip = Stop indexing — the part already indexed stays usable
status-index-complete = Indexing complete
status-index-complete-tip = File fully indexed
status-index-cancelled = Indexing cancelled
status-index-cancelled-tip = Indexing stopped: the part already indexed stays usable, the index will never be complete
status-index-failed = Indexing failed: { $reason }
status-index-failed-tip = Indexing stopped before the end of the file: the part already indexed stays usable
status-cancel-failed = Cancellation refused: { $reason }
status-index-stale = Indexing: { $percent }% at last report
status-index-stale-tip = Engine disconnected: progress is no longer followed, the value is the last one reported
status-cancel-offline-tip = Engine disconnected: cancelling will be possible once the link is restored
status-job-transport = Transport analysis
status-job-syntax_check = Syntax check
status-job-timing = Timing analysis
status-job-buffers = Buffer check
status-job-export = File export
status-job-search_rebuild = Search rebuild
status-job-video = { $job } ({ $video })
status-job-pending = { $job }: waiting
status-job-running = { $job }: running
status-job-percent = { $job }: { $percent }%
status-job-cancelled = { $job }: task cancelled
status-job-failed = { $job }: task failed ({ $reason })
status-job-tip = Engine background task on the open file
status-job-cancel-tip = Stop the task — what is already computed stays available
status-decode = Decoding: { $mode ->
    [hardware] hardware
    [software] software
    [unavailable] unavailable
   *[unknown] unknown
}
status-decode-tip = Actual decoding mode of the pictures of the shown track, as seen by the engine: hardware (GPU) or software (CPU)
status-journal = Log ({ $count })
status-journal-tip = Engine messages: lifecycle (work folder cleanup, search, settings) and decoding fallback
status-connection = { $state ->
    [up] Engine connected
    [connecting] Connecting to the engine…
    [taken-over] Application open in another tab
    [token] Bridge token required
   *[down] Engine disconnected
}
status-connection-tip = Link with the analysis engine (local bridge)
status-reconnect = Reconnect
status-reconnect-tip = Restore the link with the engine: the state of the open file is read again
status-reconnect-failed = Reconnection failed
status-take-back = Resume here
status-take-back-tip = Take over in this tab: the other tab is then disconnected
status-lang = Language
status-lang-tip = Interface language — applied live
status-lang-fr = FR
status-lang-en = EN
status-lang-failed = Language not saved: { $reason }
journal-title = Engine log
journal-empty = No message
journal-close = Close the log
journal-close-tip = Close the log (Esc)
journal-fallback = Picture { $pres }: { $reason }

## Accueil (Accueil.dc.html) et fichiers récents
welcome-label = Home
welcome-title = Open a file to analyze
welcome-intro = Transport Stream, raw elementary stream, MP4/MOV/fMP4, HLS or DASH. Multi-GB files open at once: indexing goes on in the background.
welcome-open = Open a file…
welcome-open-tip = Open a file: TS, raw ES, MP4/MOV/fMP4, HLS playlist or DASH MPD
welcome-extensions = .ts .m2ts .mts .tts .trp · .h264 .264 .avc · .h265 .265 .hevc · .m2v .mpv · .es .bin · .mp4 .mov .m4v .m4a .m4s .cmfv .cmfa · .m3u8 .m3u .mpd
welcome-extensions-tip = Recognized extensions; for any other extension, the format is asked when opening
welcome-opening = Opening { $path }…
welcome-drop-hint = or drop a file here
drop-extra = { $count ->
    [one] 1 other file ignored
   *[other] { $count } other files ignored
}
drop-directory = A folder cannot be opened: drop a file.
drop-notice-tip = File drop message, cleared after a few seconds; click it to close it
welcome-recent-title = Recent files
welcome-recent-hint = A file that is missing or changed since it was last opened is flagged
welcome-recent-clear = Clear the list
welcome-recent-clear-tip = Clear the list of recent files (the files themselves are not touched)
welcome-recent-empty = No recently opened file.
welcome-formats-title = Available formats and analyses
welcome-formats-containers = Containers and sources
welcome-formats-codecs = Codecs and tracks
welcome-formats-checks = Checks
welcome-formats-explore = Exploration
welcome-mod-ts = MPEG-2 TS / TTS
welcome-mod-ts-v = 188, 192, 204, 208-byte packets · SPTS, MPTS
welcome-mod-ts-tip = ISO/IEC 13818-1
welcome-mod-es = Raw ES
welcome-mod-es-v = H.264/AVC · H.265/HEVC · MPEG-2 Video
welcome-mod-es-tip = Video elementary streams without a container
welcome-mod-mp4 = MP4 / MOV / fMP4
welcome-mod-mp4-v = ISO BMFF, QuickTime, CMAF · lone fragment
welcome-mod-mp4-tip = ISO/IEC 14496-12 and 14496-14; box tree, tracks and fragments
welcome-mod-hls = HLS
welcome-mod-hls-v = TS and fMP4 segments
welcome-mod-hls-tip = RFC 8216; a live stream is read once, when opened; encrypted content is flagged, never decrypted
welcome-mod-dash = DASH
welcome-mod-dash-v = fMP4 and TS segments
welcome-mod-dash-tip = ISO/IEC 23009-1; a live stream is read once, when opened; encrypted content is flagged, never decrypted
welcome-mod-source = Sources
welcome-mod-source-v = local file, HTTP or HTTPS URL · local copy of an HLS or DASH source
welcome-mod-source-tip = Remote content is opened in place, or downloaded then opened
welcome-mod-video = Video
welcome-mod-video-v = H.264/AVC, H.265/HEVC, MPEG-2 Video: decoded and analyzed
welcome-mod-video-tip = SDR, HDR10, HDR10+, HLG and Dolby Vision told apart; any other video codec (AV1, VP9, VC-1…) is listed, not analyzed
welcome-mod-audio = Audio
welcome-mod-audio-v = AAC, AC-3, E-AC-3, MPEG Audio: recognized, not analyzed
welcome-mod-audio-tip = Frames located and aligned with the picture, audio/video offset measured; no decoding, playback or content analysis
welcome-mod-subtitles = Subtitles
welcome-mod-subtitles-v = DVB, teletext, WebVTT, TTML: recognized, not decoded
welcome-mod-subtitles-tip = DVB and teletext in TS; WebVTT, TTML, tx3g and CEA-608 as MP4 tracks; in HLS and DASH, tracks listed with the manifest
welcome-mod-ads = Advertising
welcome-mod-ads-v = SCTE-35, HLS and DASH markers: located, content not decoded
welcome-mod-ads-tip = SCTE-35 sections of a TS, emsg of an fMP4, EXT-X-CUE-OUT/IN, EXT-X-DATERANGE and EventStream, placed on the pictures when their time is known; SCTE-35 content is not decoded
welcome-mod-metadata = Metadata
welcome-mod-metadata-v = timed ID3, emsg (fMP4): located, content not decoded
welcome-mod-metadata-tip = Events placed on the pictures; other data are listed as tracks, without content analysis
welcome-mod-tr = TR 101 290
welcome-mod-tr-v = priorities 1 and 2 (not 3), TS only
welcome-mod-tr-tip = ETSI TR 101 290: synchronization, continuity, PAT, PMT, CAT, CRC, PCR and PTS; priority 3 indicators are not checked
welcome-mod-conformance = Video conformance
welcome-mod-conformance-v = profile, level, unit and output order, HDR · DVB optional
welcome-mod-conformance-tip = H.264, HEVC and MPEG-2 against their standard; the DVB rules (ETSI TS 101 154), TS only, are enabled in the settings
welcome-mod-timing = Timing, buffers
welcome-mod-timing-v = margin, cadence, audio/video offset · T-STD, CPB, DPB, VBV
welcome-mod-timing-tip = Timestamps and buffers of the reference decoder; whatever a container does not allow to measure is stated, with the reason
welcome-mod-declared = MP4 / CMAF
welcome-mod-declared-v = boxes, tables, fragments · declared versus measured
welcome-mod-declared-tip = Declared key frames, codec configuration, dimensions, colors, durations and bitrates, compared with the stream
welcome-mod-manifests = HLS / DASH
welcome-mod-manifests-v = syntax, unreachable segments, durations, bitrate, alignment
welcome-mod-manifests-tip = Playlists and MPDs are checked, then compared with their segments and from one variant to another
welcome-mod-structure = Structure
welcome-mod-structure-v = PAT, CAT, PMT, SDT · MP4 boxes · variants and segments
welcome-mod-structure-tip = Tree of the file or of the manifest
welcome-mod-bitrate = Bitrates
welcome-mod-bitrate-v = per PID, over time (TS)
welcome-mod-bitrate-tip = Table and graph of the bitrate of each PID of a TS
welcome-mod-syntax = Syntax
welcome-mod-syntax-v = bit by bit: VPS/SPS/PPS, SEI, slice headers
welcome-mod-syntax-tip = Syntax elements of each picture, with their bytes; in MPEG-2, sequence, GOP and picture headers
welcome-mod-image = Picture
welcome-mod-image-v = 50–400% zoom, Y/U/V, slices, tiles
welcome-mod-image-tip = Decoded picture, components and partitioning grid
welcome-mod-report = Report
welcome-mod-report-v = filters, grouping · CSV, text, diagnostic export
welcome-mod-report-tip = Analysis messages, filterable and exportable; the diagnostic describes a defect with no real name or file content
recent-list-label = Recent files
recent-list-tip = Arrows to choose a file, Enter to open it
recent-col-name = Name
recent-col-size = Size
recent-col-dir = Location
recent-col-opened = Opened
recent-col-state = State
recent-state-checking = Checking…
recent-state-ok = Available
recent-state-missing = Missing
recent-state-changed = Changed
recent-size-unknown = —
recent-state-unknown = Unknown state
recent-info-missing = File not found: moved, deleted or drive disconnected
recent-info-changed = Changed since it was last opened: { $size }, on { $date }
recent-info-unknown = File state not checked: the host did not answer
recent-row-tip = { $path } — Enter to open it

## Fenêtre d'ouverture (navigation dans le disque local, saisie du chemin, autocomplétion)
open-dlg-title = Open a file
open-dlg-hint = Transport Stream, raw elementary stream, MP4/MOV/fMP4, HLS playlist or DASH MPD. Double-click or Enter to open a file or enter a folder; Backspace goes up to the parent folder.
open-dlg-suggestions = Folder entries
open-dlg-completion-failed = Suggestions unavailable: type the full path.
open-dlg-open = Open
open-dlg-open-tip = Open the chosen file, or the typed path (Enter)
open-dlg-cancel-tip = Close this dialog without opening anything (Esc)
open-dlg-title-init = Choose the initialization segment
open-dlg-hint-init = Initialization segment of the open fragment (init.mp4, a moov without samples). Double-click or Enter to choose it or enter a folder; Backspace goes up to the parent folder.
open-dlg-choose = Choose
open-dlg-choose-tip = Designate the chosen file, or the typed path, as the fragment’s initialization segment, without opening it (Enter)
open-crumbs-label = Current folder
open-crumb-tip = Go to folder { $path }
open-places-label = Shortcuts
open-home = Home folder
open-home-tip = Go to the home folder
open-recent = Recent
open-recent-tip = List recently opened files
open-root = Root
open-root-tip = Go to the root of the disk (/)
open-list-label = Folder contents
open-recent-list-label = Recent files
open-list-tip = Arrows to choose, Enter or double-click to open, Backspace to go up, letters to jump to a name
open-col-name = Name
open-col-name-tip = Sort by name; click again: reverse order
open-col-size = Size
open-col-size-tip = Sort by size; click again: reverse order
open-col-date = Date
open-col-date-tip = Sort by modification date; click again: reverse order
open-list-missing = Folder not found
open-list-denied = Access to this folder denied
open-list-unavailable = Folder listing unavailable
open-list-truncated = Incomplete list: folder with more than 10,000 entries, or only partly read
open-list-empty = No entry to show.
open-recent-empty = No recently opened file.
open-show-all = All files
open-show-all-tip = Show all files, not only openable formats (TS, raw ES, extensions remembered in the settings)
open-show-hidden = Hidden files
open-show-hidden-tip = Show files and folders whose name starts with a dot
menu-file-close = Close the file
menu-file-close-tip = Close the open file and go back to the home screen
menu-file-quit = Quit the application
menu-file-quit-tip = Stop the application (engine and local server); the tab can then be closed
stopped-title = Application stopped
stopped-body = You can close this tab.
update-banner = Application update
update-banner-text = The application has been updated: restart it to use the new version.
update-banner-serve = The old service has been removed: stop it with
update-banner-serve-then = then start media-analyzer again.

## Choix du format (extension inconnue, état needs_format)
fmt-dlg-title = Choose the file format
fmt-dlg-body = The “{ $ext }” extension is not recognized: choose the format to read this file in.
fmt-dlg-body-noext = This file has no extension: choose the format to read it in.
fmt-dlg-detected = Format recognized in the content: { $format }
fmt-dlg-undetected = No format recognized in the content.
fmt-dlg-formats = File format
fmt-ts = MPEG-2 TS
fmt-ts-tip = Transport Stream (ISO/IEC 13818-1)
fmt-h264 = H.264/AVC
fmt-h264-tip = Raw H.264/AVC elementary stream (ISO/IEC 14496-10)
fmt-hevc = H.265/HEVC
fmt-hevc-tip = Raw H.265/HEVC elementary stream (ISO/IEC 23008-2)
fmt-mpeg2 = MPEG-2 Video
fmt-mpeg2-tip = Raw MPEG-2 Video elementary stream (ISO/IEC 13818-2)
fmt-dlg-remember = Always open “{ $ext }” files in this format
fmt-dlg-remember-tip = Remember the association in the settings: the next file with this extension opens directly
fmt-dlg-open = Open
fmt-dlg-open-tip = Open the file in the chosen format
fmt-dlg-cancel-tip = Do not open this file (Esc)
## Settings (Reglages.dc.html)
set-title = Settings
set-close = Close
set-close-tip = Close without applying (Esc)
set-sections = Settings sections
set-sections-tip = Up and down arrows: change section
set-nav-note = Settings open on the section of the current analysis. Sections of future analyses will appear here.
set-sec-display = Display
set-sec-display-desc = Language, theme and presentation of numeric values.
set-sec-logs = Logs
set-sec-logs-desc = Report volume and export format.
set-sec-tr101290 = TS / TR 101 290
set-sec-tr101290-desc = Transport Stream conformance tests per ETSI TR 101 290. Each test can be disabled; thresholds apply to the next analysis.
set-sec-video = Video
set-sec-video-desc = Decoding, frame-by-frame navigation and formats forced at opening.
set-check-all = Check all
set-check-all-tip = Enable or disable every option of this section
set-loading = Reading the settings…
set-grp-interface = Interface
set-grp-values = Values
set-language = Language
set-language-tip = Applied live, without restart; “System” follows the system language
set-lang-system = System
set-theme = Theme
set-theme-tip = The dark theme makes the picture stand out; “System” follows the system theme
set-theme-dark = Dark
set-theme-light = Light
set-theme-system = System
set-density = Table density
set-density-tip = Row height of the tables
set-density-compact = Compact
set-density-comfortable = Comfortable
set-syntax-hex = Show syntax values in hexadecimal by default
set-syntax-hex-tip = Switch also available in the Syntax view (Ctrl+H)
set-hex-upper = Uppercase hexadecimal digits
set-hex-upper-tip = PIDs and hexadecimal values: 0x01F4 rather than 0x01f4 (tree, syntax, transport)
set-work-dir = Working folder
set-work-dir-tip = Working databases of the opened files; empty: default folder. Arrows: suggested folders
set-work-dir-placeholder = Default folder
set-work-dir-suggestions = Suggested folders
set-work-dir-note = A new folder applies to the next opened file; the open file keeps its database.
set-completion-failed = Suggested folders unavailable: type the full path.
set-grp-volume = Volume
set-mute = Mute a message type after N occurrences
set-mute-tip = Further occurrences are counted but not listed; taken into account at the next opened file
set-mute-n = N =
set-grp-export = Export
set-export-format = Default export format
set-export-format-tip = Format offered when exporting the report
set-grp-general = General
set-launch = Start analyses at the end of indexing
set-launch-tip = Automatic: launched with hardware decoding, left on demand with software decoding. A remote MP4 or a TS read over HTTP always waits for a request: each analysis would download it
set-launch-auto = Automatic
set-launch-on-demand = On demand
set-launch-always = Always
set-tei = Ignore packets with transport_error_indicator = 1
set-tei-tip = These packets are then not analyzed by the other checks
set-rate-window = Mean bitrate window
set-rate-window-tip = Duration over which the mean bitrate is computed, from { $min } to { $max } s
set-thr-interval = Max interval
set-thr-delay = Delay
set-thr-jump = Max jump
set-thr-tolerance = Tolerance ±
set-thr-tip = Threshold of the indicator, applied at the next analysis
set-unit-ms = ms
set-unit-ns = ns
set-unit-s = s
set-pid-all = 1.6: also watch data streams (subtitles, Teletext, SCTE-35)
set-pid-all-tip = Otherwise only video and audio streams and PCR PIDs are watched (TR 101 290 §5.2.1)
set-grp-decoding = Decoding
set-hw = Hardware decoding (VA-API) when available
set-hw-tip = Automatic switch to software decoding on failure; unchecked: always software
set-gops = Number of GOPs decoded on a jump
set-gops-tip = From { $min } to { $max }; more GOPs: smoother backward navigation, more memory
set-gops-unit = GOP
set-grp-formats = Formats forced by extension
set-ext = Extension
set-ext-tip = File extension; stored in lowercase, without dot
set-ext-format = Format
set-ext-format-tip = Format in which files with this extension are opened
set-ext-remove = Remove
set-ext-remove-tip = Remove this association
set-ext-add = Add an extension
set-ext-add-tip = Force a format for a new extension
set-ext-none = No forced format: the format is recognized from the file content.
set-ext-empty = Empty extension
set-ext-collision = Extension “{ $ext }” entered twice
set-num-invalid = whole number expected
set-tr-note = TR 101 290 changes rerun the analysis of the open file, unless it has to be downloaded again: it then waits for your request.
set-cancel-tip = Close without applying (Esc)
set-apply = Apply
set-apply-tip = Apply without closing
set-ok = OK
set-ok-tip = Apply and close (Enter)
set-saving = Saving…
set-saved = Settings applied
set-save-failed = Settings not applied: { $reason }
set-overridden = { $count ->
    [one] Your choice replaced a value the engine changed while you were editing: { $fields }
   *[other] Your choices replaced values the engine changed while you were editing: { $fields }
}
set-ovr-ext = extension .{ $ext }
set-ovr-indicators = checked indicators
set-unapplied = Changes made while saving were not applied
set-invalid = Fix the flagged fields before applying
set-clamped-title = Values brought back by the engine
set-sec-network = Network
set-sec-network-desc = HTTP and HTTPS access to playlists and segments. No request freezes the interface: every wait is visible and cancellable.
set-sec-workspace = Workspace
set-sec-workspace-desc = Folder holding the databases of open contents and the cache of downloaded or reconstructed segments.
set-sec-ott = OTT
set-sec-ott-desc = HLS and DASH sources: reconstruction of live segments and check of segment alignment across variants.
set-sec-mp4 = MP4
set-sec-mp4-desc = MP4, MOV and fMP4 files: comparison of what the file declares with what its stream measures.
set-net-grp-timeouts = Timeouts and retries
set-net-connect = Connection timeout
set-net-connect-tip = Maximum time to establish the TCP and TLS connection, from { $min } to { $max } ms
set-net-read = Read timeout
set-net-read-tip = Maximum time of each read without data, from { $min } to { $max } ms
set-net-retries = Retries on failure
set-net-retries-tip = New attempts on network error or HTTP 5xx, from 0 to { $max }
set-net-grp-certs = Certificates
set-net-ca = CA or certificate file
set-net-ca-tip = PEM file added to the system authorities (lab CA, self-signed certificate); empty: system authorities only. Arrows: suggested folders and files
set-net-ca-placeholder = System authorities only
set-net-ca-suggestions = Suggested folders and files
set-net-insecure = Ignore certificate errors
set-net-insecure-tip = Off by default. For a test server only: the connection is no longer authenticated.
set-net-insecure-warn = The HTTPS connection is no longer verified: a third party could impersonate the server. Prefer declaring the certificate above. A “Certificate ignored” mark stays visible in the status bar.
set-net-grp-recent = Recent URLs
set-net-forget-credentials = Don’t remember credentials in the recents
set-net-forget-credentials-tip = Off by default: an opened URL is kept whole in the recents, credentials (user and password) and query string included, and reopens without retyping. On: user and password are removed from the recents and from the initialization segments remembered for fragments, including those already kept; the query string is kept. Preference of this interface
set-net-note = Applies to the next URL opened; the open content is not re-read.
set-ws-grp-folder = Folder
set-ws-max = Maximum size
set-ws-max-tip = Databases and segment cache, from { $min } to { $max } MiB; beyond, indexing stops and results stay partial. Applied at once
set-ws-max-hint = i.e. { $size }
set-ws-used = Space used
set-ws-used-of = { $used } of { $max }
set-ws-free = { $free } free on disk
set-ws-used-loading = Reading the space used…
set-ws-used-failed = Space used unavailable: { $reason }
set-ws-grp-cleanup = Cleanup
set-ws-empty = Empty the workspace…
set-ws-empty-tip = Deletes the databases and the segment cache; asks for confirmation
set-ws-empty-busy = Unavailable: a content is open. Close it first.
set-ws-empty-confirm = Delete { $size } of databases and segments? This cannot be undone.
set-ws-empty-confirm-label = Confirm emptying the workspace
set-ws-empty-yes = Empty
set-ws-empty-yes-tip = Delete the databases and the segment cache now
set-ws-empty-no-tip = Keep the workspace as it is (Esc)
set-ws-emptying = Emptying…
set-ws-emptied = { $count ->
    [0] Workspace emptied: no file to delete
    [one] Workspace emptied: { $count } file deleted, { $size } freed
   *[other] Workspace emptied: { $count } files deleted, { $size } freed
}
set-ws-empty-failed = Workspace not emptied: { $reason }
set-ott-grp-recon = Reconstruction
set-ott-recon = Reconstruct segments not listed in a live playlist
set-ott-recon-tip = Probes the server for segments that left the playlist window; they are marked “R”. Applies at the next opening
set-ott-grp-align = Segment alignment across variants
set-ott-tolerance = Segment alignment tolerance
set-ott-tolerance-tip = Allowed gap between the segment starts of each variant and those of the base variant, from 0 to { $max } ms; 0: automatic
set-ott-tolerance-note = 0: automatic (half the duration of a picture). Compares the variants of a playlist with each other; unrelated to aligning the tracks of a program on a picture (Video view).
set-unit-mib = MiB
set-unit-pct = %
set-mp4-grp-rates = Declared bit rates
set-mp4-bitrate-tol = Declared bit rate tolerance
set-mp4-bitrate-tol-tip = Allowed gap between the bit rates declared by btrt and esds and those measured on the samples, from { $min } to { $max } %
set-mp4-bitrate-tol-note = The average bit rate is reported if it differs from the measured one by more than this share; the max bit rate is reported if the max measured over one second exceeds it by more than this share (unless the declared max equals the declared average, as FFmpeg writes it: it is then not compared). Applies the next time a file is opened.

## Open URL (OpenUrlDialog.dc.html, UI.URL.01)
menu-file-open-url = Open URL…
menu-file-open-url-tip = Open an HLS playlist, a DASH manifest or a file over HTTP or HTTPS
open-url-title = Open URL
open-url-field = URL of an HLS playlist, a DASH manifest, a segment or a file
open-url-err-empty = Type a URL
open-url-err-scheme = Only http:// and https:// are accepted
open-url-err-syntax = Malformed URL: scheme, "://", host and no spaces (encode them as %20)
open-url-ok-m3u8 = Valid URL · HLS playlist (.m3u8)
open-url-ok-mpd = Valid URL · DASH manifest (.mpd)
open-url-ok-other = Valid URL · the type will be detected on read
open-url-recent = Recent URLs
open-url-recent-tip = Pick this URL, remembered as typed, credentials included
open-url-recent-bare-tip = Pick this URL; its credentials are not remembered (setting)
open-url-recent-cert = certificate ignored
open-url-recent-cert-tip = Last opened with “Ignore certificate errors”
open-url-hint = Enter: open · ↓: recent URLs
open-url-close = Close
open-url-close-tip = Close (Esc)
open-url-cancel-tip = Esc
open-url-open = Open
open-url-open-tip = Open the URL (Enter)
welcome-open-url = Open URL…
welcome-open-url-tip = Open an HLS playlist, a DASH manifest or a file over HTTP or HTTPS
recent-info-url = URL: state not checked before opening; remembered as typed, credentials included
recent-info-url-bare = URL: state not checked before opening; its credentials are not remembered (setting)
err-net-unreachable = Server unreachable: { $url }.
err-net-timeout = Timed out: the server no longer responds ({ $url }).
err-net-status = The server refused the request: HTTP status { $status } ({ $url }).
err-net-certificate = Certificate rejected: the secure connection could not be verified ({ $url }).
err-net-protocol = Invalid or interrupted server response ({ $url }).
err-net-too-large = Resource too large to be read in one piece: the server does not support partial reads (Range). Download the file, then open it locally ({ $url }).
err-net-cancelled = Request cancelled ({ $url }).
err-net-refused = Resource refused: a playlist read over the network can only point to an HTTP or HTTPS resource ({ $url }).
err-net-not-copied = Not in the local copy: { $url }. Nothing was requested from the server.
err-net-not-copied-pending = Not received yet, the local copy was interrupted: { $url }. Nothing was requested from the server.
err-net-not-copied-not-media = Not in the local copy, the server gave a manifest instead of media: { $url }.
err-net-not-copied-unreadable = Not in the local copy, the playlist received is unreadable: { $url }.
err-net-not-copied-place = Not in the local copy, its file could not be written: { $url }.
err-net-not-copied-uncopiable = Not in the local copy, its Representation cannot be copied: { $url }.
err-net-copy-altered = Local copy modified: the file of { $url } is missing, unreadable or has changed. Start the same copy again to repair it.

## Segments and Variants tabs (UI.SEG.TAB.01)

tab-segments = Segments
tab-segments-tip = Segment table of the analyzed variant: origin, duration, messages, events
tab-segments-fmp4-tip = Table of the file’s fragments: start, duration, size, messages, events
tab-variants = Variants
tab-variants-tip = Summary of the manifest’s variants and renditions, with their alignment
seg-sub-label = Segments sub-views
seg-sub-segments = Segments
seg-sub-segments-tip = Segment table of the analyzed variant
seg-sub-segments-fmp4-tip = Table of the file’s fragments (moof and mdat)
seg-sub-events = Events
seg-sub-events-tip = Full list of the variant’s events: SCTE-35, ID3, EXT-X-DATERANGE
seg-sub-alignment = Segment alignment
seg-sub-alignment-tip = Segment boundaries of each variant, aligned on the base variant, with offsets
seg-table = Segment table of the variant
seg-table-tip = Arrows to browse, click for the segment detail, Enter or double-click to go to its first picture
seg-col-n = No.
seg-col-n-tip = Rank in the variant
seg-col-seq = Sequence
seg-col-seq-tip = Media sequence number (RFC 8216 §4.3.3.2)
seg-col-origin = Origin
seg-col-origin-tip = Listed: in the manifest; reconstructed: found on the server
seg-col-uri = URI
seg-col-uri-tip = File name; full URI in the tooltip
seg-col-start = Start
seg-col-start-tip = Start within the variant
seg-col-duration = Duration
seg-col-duration-tip = Declared EXTINF, or “≈” measured on the PTS
seg-col-size = Size
seg-col-size-tip = Segment size, once known
seg-col-state = State
seg-col-state-tip = Aggregated LED and number of errors ● and warnings ▲
seg-col-events = Events
seg-col-events-tip = Number of events in the segment (bytes and manifest)
seg-origin-listed = listed
seg-origin-reconstructed = reconstructed
seg-state-unread = not read
seg-state-cached = cached
seg-state-read = read
seg-state-missing = missing ({ $reason })
seg-error-timeout = timed out
seg-error-unreachable = server unreachable
seg-error-certificate = certificate refused
seg-error-protocol = protocol error
seg-error-too-large = too large
seg-error-cancelled = cancelled
seg-error-refused = refused
seg-error-not-copied = not in the local copy
seg-error-not-copied-pending = not received yet, copy interrupted
seg-error-not-copied-not-media = not copied: manifest received instead of media
seg-error-not-copied-unreadable = not copied: playlist received unreadable
seg-error-not-copied-place = not copied: file could not be written
seg-error-not-copied-uncopiable = not copied: Representation impossible to copy
seg-error-copy-altered = file of the copy missing, unreadable or changed
seg-error-gap = declared by EXT-X-GAP
seg-row-tip = { $uri } — { $state } — double-click or Enter: first picture
seg-none = No segment
seg-total = { $n ->
    [one] { $count } segment
   *[other] { $count } segments
}
seg-legend = Origin
seg-legend-missing = missing
seg-no-frame = No picture indexed in this segment yet
seg-go-failed = Picture unavailable: { $reason }
seg-detail-label = Segment detail
seg-detail-none = Choose a segment to see its notable packets and its events
seg-detail-none-boxes = Choose a fragment to see its boxes and its events
seg-detail-title = Segment { $seq }
seg-detail-go = Go to first picture
seg-detail-go-tip = Go to the segment’s first picture (Enter or double-click in the table)
seg-detail-copy = Copy URL
seg-detail-copy-tip = Copy the segment’s full URL, credentials included
seg-detail-copied = URL copied
seg-detail-copy-failed = Copy failed
seg-detail-packets = Notable packets
seg-detail-no-packets = No notable packet found
seg-detail-col-packet = Packet
seg-detail-col-offset = Byte
seg-detail-col-pid = PID
seg-detail-col-table = Type
seg-detail-col-version = Version
seg-detail-events = Segment events
seg-detail-no-events = No event in this segment
seg-event-source-manifest = manifest
seg-event-line = line { $line }
seg-event-source-segment = segment · PID { $pid }
seg-event-source-emsg = segment · emsg
seg-event-source-track = segment · track { $track }
seg-event-source-fragment-emsg = fragment · emsg
seg-event-source-fragment-track = fragment · track { $track }
seg-event-unplaced = not placed

ev-title = Events
ev-hint = Double-click or Enter: go to picture
ev-table = Events of the variant
ev-table-tip = Arrows to browse, Enter or double-click to go to the event’s picture
ev-col-type = Type
ev-col-type-tip = Kind of event
ev-col-origin = Origin
ev-col-origin-tip = Manifest: playlist tag; segment: data inside the segment
ev-col-time = Time
ev-col-time-tip = Time within the variant, or “not placed”
ev-col-segment = Segment
ev-col-segment-tip = Rank of the segment carrying the event
ev-col-frame = Picture
ev-col-frame-tip = Picture (decode order) starting at or before the event’s byte
ev-col-scheme = Scheme
ev-col-scheme-tip = Scheme or class of the event
ev-col-id = Identifier
ev-col-id-tip = Event identifier
ev-col-duration = Duration
ev-col-duration-tip = Duration announced by the event
ev-col-data = Data
ev-col-data-tip = Payload in hexadecimal (in full below the list)
ev-none = No event
ev-row-tip = { $kind } · { $time } — double-click or Enter: go to picture
ev-total = { $n ->
    [one] { $count } event
   *[other] { $count } events
}
ev-data-label = Event data
ev-data-none = Choose an event to see its data in hexadecimal
ev-data-title = { $kind } no. { $seq }, data in hexadecimal

al-title = Segment alignment
al-toolbar = Comparison settings
al-base = Base variant:
al-base-tip = Variant whose segment starts are the reference (the first analyzable video variant)
al-base-mark = base
al-tolerance = Tolerance:
al-tolerance-tip = Allowed gap between segment starts (Settings › OTT)
al-tolerance-auto = automatic (half a picture duration)
al-window = Sequences:
al-out-count = { $n ->
    [0] no offset out of tolerance
    [one] { $count } offset out of tolerance
   *[other] { $count } offsets out of tolerance
}
al-prev = Previous sequences
al-next = Next sequences
al-range = { $first }–{ $last } of { $total }
al-none = No sequence measured yet
al-shared = same playlist: { $variants }
al-aligned = aligned
al-unreachable = playlist unreachable
al-unmeasured = not measured yet
al-cell-tip = Sequence { $seq }, { $variant }: start { $start }, offset { $offset }
al-cell-out-tip = Sequence { $seq }, { $variant }: { $offset } from the base variant ({ $base }), out of tolerance ({ $tolerance })
al-cell-none-tip = Sequence { $seq }, { $variant }: start not measured
al-legend-boundary = segment start
al-legend-out = offset out of tolerance
al-legend-reconstructed = outside the listed window

vs-title = Variants and renditions summary
vs-tolerance = Alignment tolerance:
vs-counts = { $variants ->
    [one] 1 variant
   *[other] { $variants } variants
} · { $renditions ->
    [0] no rendition
    [one] 1 rendition
   *[other] { $renditions } renditions
}{ $unreachable ->
    [0] {""}
    [one] {" · 1 unreachable"}
   *[other] {" · "}{ $unreachable } unreachable
}
vs-col-state = State
vs-col-name = Variant / rendition
vs-col-rate = Bitrate
vs-col-resolution = Resolution
vs-col-codecs = Codecs
vs-col-segments = Segments
vs-col-align = Segment alignment
vs-col-align-tip = Segment starts compared with the base variant; details in Segments › Segment alignment
vs-col-encryption = Encryption
vs-col-action = Action
vs-segments = { $n ->
    [one] { $count } segment · { $duration }
   *[other] { $count } segments · { $duration }
}
vs-unreachable = unreachable ({ $reason })
vs-align-base = base
vs-align-base-tip = Base variant of the segment alignment
vs-align-ok = aligned
vs-align-ok-tip = { $variant }: segment starts within tolerance
vs-align-out-tip = { $variant }: { $n ->
    [one] 1 segment out of tolerance
   *[other] { $n } segments out of tolerance
}, worst offset { $offset } (sequence { $seq })
vs-align-none = not measured
vs-encrypted = encrypted
vs-clear = none
vs-analyze = Analyze
vs-analyze-tip = Analyze this variant: thumbnails, views and report (double-click on the row)
vs-analyzed = Analyzed
vs-analyze-failed = Analysis refused: { $reason }
vs-m9 = With M9
vs-m9-tip = Audio analysis comes with M9
vs-foot = Double-click on a row or “Analyze”: analyze the variant. Server segments are reconstructed only on analysis (Settings › OTT).
vs-align-out = { $count } out of tolerance
vs-align-out-far-tip = { $variant }: { $n ->
    [one] 1 segment out of tolerance
   *[other] { $n } segments out of tolerance
}, beyond the strip’s sequences (details in Segments › Segment alignment)
vs-align-window = Strip: sequences { $first }–{ $last } of { $total }
al-out-count-page = { $n ->
    [0] no offset out of tolerance on this page
    [one] { $count } offset out of tolerance on this page
   *[other] { $count } offsets out of tolerance on this page
}
al-out-elsewhere = { $n ->
    [one] { $count } out of tolerance, on another page
   *[other] { $count } out of tolerance, on other pages
}

## Manifest tab (UI.MANIFEST.01, HLS.RECON.07, RPT.POS.01)

tab-manifest = Manifest
tab-manifest-tip = Manifest text with messages in the margin and reconstructed segments
manifest-toolbar = Manifest view tools
manifest-playlist = Displayed playlist
manifest-playlist-tip = Master, variant or rendition playlist; also follows the selection in the tree (arrows to change)
manifest-playlist-item-tip = Show the { $playlist } playlist
manifest-pl-master = Master
manifest-pl-rendition = Rendition { $number }
manifest-show-reconstructed = Show reconstructed lines
manifest-show-reconstructed-tip = Inserts the segments found on the server at their place, as unnumbered synthetic lines. Unchecked: exact original text.
manifest-readonly = Original text · read-only
manifest-readonly-tip = The text received from the server is never modified, URL credentials included; lines added by the analysis are marked and unnumbered
manifest-lines = { $n ->
    [one] { $count } line
   *[other] { $count } lines
}
manifest-copy = Copy
manifest-copy-tip = Copy the original text, URL credentials included, without the reconstructed lines; line endings normalized (LF)
manifest-copied = Text copied
manifest-copy-failed = Copy failed
manifest-count-errors = { $n ->
    [0] no errors
    [one] { $count } error
   *[other] { $count } errors
} on the lines of this playlist
manifest-count-warnings = { $n ->
    [0] no warnings
    [one] { $count } warning
   *[other] { $count } warnings
} on the lines of this playlist
manifest-count-infos = { $n ->
    [0] no information messages
    [one] { $count } information message
   *[other] { $count } information messages
} on the lines of this playlist
manifest-text = Text of the { $playlist } playlist
manifest-text-tip = Arrows, Page Up/Down, Home and End to browse; Enter on a line with messages: see them in the report; ← and → on a line: scroll it sideways (long lines); Enter, ← or → on a reconstructed block: expand or collapse it
manifest-reconstructed-mark = reconstructed
manifest-reconstructed-tip = Synthetic line: segment found on the server, missing from the playlist (unnumbered)
manifest-block = { $n ->
    [one] { $count } reconstructed segment
   *[other] { $count } reconstructed segments
}
manifest-margin-tip = Line { $line }: { $errors ->
    [0] no errors
    [one] 1 error
   *[other] { $errors } errors
}, { $warnings ->
    [0] no warnings
    [one] 1 warning
   *[other] { $warnings } warnings
}, { $infos ->
    [0] no information messages
    [one] 1 information message
   *[other] { $infos } information messages
}. Muted occurrences included. Click: filter the report on this line
manifest-legend-line = file line number
manifest-legend-margin = report messages on the line (click: filter the report on the line)
report-line-filter = line { $line } of { $playlist }
report-line-filter-tip = Report limited to the messages of this manifest line. Click, Enter or Delete: remove this filter
report-line-filter-remove = Remove the filter “{ $filter }”
report-pos-manifest = { $playlist } · line { $line }
report-pos-manifest-tip = Open the Manifest view at this line
report-reconstructed = reconstructed
report-reconstructed-tip = Concerns a reconstructed segment (outside the manifest)

## MP4 box fields (clés de ma_bmff::FIELD_KEYS, Tâche 6b)
box-field-acmod = Audio coding mode (acmod)
box-field-algorithm-id = Encryption algorithm
box-field-alternate-group = Alternate group
box-field-assignment-type = Assignment type
box-field-atleast-one-flag = At least one event
box-field-audio-object-type = Audio object type
box-field-aux-info-type = Auxiliary information type
box-field-aux-info-type-parameter = Auxiliary information type parameter
box-field-avc-level-indication = AVC level
box-field-avc-profile-indication = AVC profile
box-field-avg-bitrate = Average bitrate
box-field-avg-pdu-size = Average PDU size
box-field-balance = Balance (8.8)
box-field-base-data-offset = Base data offset
box-field-base-media-decode-time = Base media decode time
box-field-bit-depth = Bit depth
box-field-bit-rate-code = Bit rate code
box-field-bl-present-flag = Base layer present
box-field-brand = Brand
box-field-bsid = Bitstream ID (bsid)
box-field-bsmod = Bitstream mode (bsmod)
box-field-buffer-size-db = Decoding buffer size
box-field-bytes-per-frame = Bytes per frame
box-field-channel-configuration = Channel configuration
box-field-channel-count = Channel count
box-field-channel-mapping-family = Channel mapping family
box-field-chroma-sample-position = Chroma sample position
box-field-chroma-subsampling = Chroma subsampling
box-field-chroma-subsampling-x = Horizontal chroma subsampling
box-field-chroma-subsampling-y = Vertical chroma subsampling
box-field-chunk-offset = Chunk offset
box-field-clean-aperture-height-d = Clean aperture height (denominator)
box-field-clean-aperture-height-n = Clean aperture height (numerator)
box-field-clean-aperture-width-d = Clean aperture width (denominator)
box-field-clean-aperture-width-n = Clean aperture width (numerator)
box-field-codec-initialization-data = Codec initialization data
box-field-codec-initialization-data-size = Codec initialization data size
box-field-colour-primaries = Colour primaries
box-field-colour-type = Colour type
box-field-composition-end-time = Composition end time
box-field-composition-start-time = Composition start time
box-field-composition-to-dts-shift = Composition to DTS shift
box-field-compressor-name = Compressor name
box-field-config-obus = Configuration OBUs
box-field-configuration-version = Configuration version
box-field-constant-iv = Constant IV
box-field-creation-time = Creation time
box-field-crypt-byte-block = Encrypted blocks in pattern
box-field-data = Data
box-field-data-format = Original format
box-field-data-offset = Data offset
box-field-data-reference-index = Data reference index
box-field-data-size = Data size
box-field-data-type = Data type
box-field-default-algorithm-id = Default encryption algorithm
box-field-default-constant-iv = Default constant IV
box-field-default-constant-iv-size = Default constant IV size
box-field-default-crypt-byte-block = Default encrypted blocks in pattern
box-field-default-group-description-index = Default group description index
box-field-default-is-protected = Protected by default
box-field-default-iv-size = Default IV size
box-field-default-kid = Default KID
box-field-default-length = Default length
box-field-default-per-sample-iv-size = Default per-sample IV size
box-field-default-sample-description-index = Default sample description index
box-field-default-sample-duration = Default sample duration
box-field-default-sample-flags = Default sample flags
box-field-default-sample-info-size = Default sample information size
box-field-default-sample-size = Default sample size
box-field-default-skip-byte-block = Default clear blocks in pattern
box-field-dependent-flag = Dependent
box-field-depth = Colour depth
box-field-description-length = Description length
box-field-detail = Field ordering
box-field-display-primaries-x-0 = Primary 0, x
box-field-display-primaries-x-1 = Primary 1, x
box-field-display-primaries-x-2 = Primary 2, x
box-field-display-primaries-y-0 = Primary 0, y
box-field-display-primaries-y-1 = Primary 1, y
box-field-display-primaries-y-2 = Primary 2, y
box-field-duration = Duration
box-field-dv-bl-signal-compatibility-id = Base layer signal compatibility ID
box-field-dv-level = Dolby Vision level
box-field-dv-md-compression = Dolby Vision metadata compression
box-field-dv-profile = Dolby Vision profile
box-field-dv-version-major = Dolby Vision major version
box-field-dv-version-minor = Dolby Vision minor version
box-field-earliest-presentation-time = Earliest presentation time
box-field-el-present-flag = Enhancement layer present
box-field-entry = Entry
box-field-entry-count = Entry count
box-field-entry-size = Size
box-field-entry-version = Description version
box-field-event-duration = Event duration
box-field-extended-language = Extended language
box-field-field-size = Field size (bits)
box-field-fields = Fields per frame
box-field-first-chunk = First chunk
box-field-first-offset = First offset
box-field-first-sample-flags = First sample flags
box-field-fragment-absolute-time = Fragment absolute time
box-field-fragment-count = Fragment count
box-field-fragment-duration = Fragment duration
box-field-frame-count = Frames per sample
box-field-frame-duration = Frame duration
box-field-fscod = Sample rate code (fscod)
box-field-full-range-flag = Full range
box-field-general-level-idc = Level
box-field-general-profile-idc = Profile
box-field-general-profile-space = Profile space
box-field-general-tier-flag = High tier
box-field-graphics-mode = Graphics mode
box-field-greatest-decode-to-display-delta = Greatest decode to display delta
box-field-group-description-index = Group description index
box-field-grouping-type = Grouping type
box-field-grouping-type-parameter = Grouping type parameter
box-field-h-spacing = Horizontal spacing
box-field-handler-type = Handler type
box-field-height = Height
box-field-height-fraction = Height, fractional part (1/65536)
box-field-high-bitdepth = High bit depth
box-field-horiz-off-d = Horizontal offset (denominator)
box-field-horiz-off-n = Horizontal offset (numerator)
box-field-horiz-resolution = Horizontal resolution (16.16)
box-field-icc-profile = ICC profile
box-field-id = Identifier
box-field-initial-presentation-delay-minus-one = Initial presentation delay minus one
box-field-initial-presentation-delay-present = Initial presentation delay present
box-field-input-sample-rate = Input sample rate
box-field-is-leading = Leading sample
box-field-is-protected = Protected
box-field-iv = Initialization vector
box-field-iv-size = IV size
box-field-iv-size-inferred = IV size inferred
box-field-iv-size-override = Box IV size
box-field-iv-size-undecidable = IV size undecidable
box-field-kid = Key ID (KID)
box-field-kid-count = KID count
box-field-language = Language
box-field-language-code = Language code
box-field-layer = Layer
box-field-least-decode-to-display-delta = Least decode to display delta
box-field-length = Length
box-field-length-size = NAL length size
box-field-length-size-of-sample-num = Sample number length size
box-field-length-size-of-traf-num = Traf number length size
box-field-length-size-of-trun-num = Trun number length size
box-field-level = Level
box-field-level-count = Level count
box-field-level-independently-decodable = Level independently decodable
box-field-lfeon = Low frequency effects channel
box-field-locale = Locale
box-field-location = Location
box-field-major-brand = Major brand
box-field-marker = Marker
box-field-matrix-a = Matrix a (16.16)
box-field-matrix-b = Matrix b (16.16)
box-field-matrix-c = Matrix c (16.16)
box-field-matrix-coefficients = Matrix coefficients
box-field-matrix-d = Matrix d (16.16)
box-field-matrix-u = Matrix u (2.30)
box-field-matrix-v = Matrix v (2.30)
box-field-matrix-w = Matrix w (2.30)
box-field-matrix-x = Matrix x (16.16)
box-field-matrix-y = Matrix y (16.16)
box-field-max-bitrate = Maximum bitrate
box-field-max-content-light-level = Maximum content light level
box-field-max-display-mastering-luminance = Maximum mastering display luminance
box-field-max-pdu-size = Maximum PDU size
box-field-max-pic-average-light-level = Maximum picture average light level
box-field-mean = Namespace (mean)
box-field-media-rate = Rate (16.16)
box-field-media-time = Media time
box-field-message-data = Message data
box-field-min-display-mastering-luminance = Minimum mastering display luminance
box-field-minor-version = Minor version
box-field-modification-time = Modification time
box-field-monochrome = Monochrome
box-field-moof-offset = Moof offset
box-field-nal-unit = NAL unit
box-field-nal-unit-type = NAL unit type
box-field-name = Name
box-field-namespace = Namespace
box-field-next-track-id = Next track ID
box-field-notice = Notice
box-field-ntp-timestamp = NTP timestamp
box-field-num-leading-samples = Leading samples
box-field-num-leading-samples-known = Leading samples known
box-field-number-of-entry = Number of entries
box-field-number-of-frames = Frames per second (rounded)
box-field-number-of-schemes = Number of schemes
box-field-object-type-indication = Object type indication
box-field-offset = Offset
box-field-opcolor-blue = Operation colour, blue
box-field-opcolor-green = Operation colour, green
box-field-opcolor-red = Operation colour, red
box-field-other-schemes-flag = Other schemes possible
box-field-output-channel-count = Output channels
box-field-output-gain = Output gain (Q7.8 dB)
box-field-padding-flag = Padding
box-field-per-sample-iv-size = Per-sample IV size
box-field-pre-defined = Component type
box-field-pre-skip = Pre-skip
box-field-presentation-time = Presentation time
box-field-presentation-time-delta = Presentation time delta
box-field-profile = Profile
box-field-profile-compatibility = Profile compatibility
box-field-range-count = Range count
box-field-ranges = Ranges (level:size)
box-field-rate = Rate (16.16)
box-field-reference-count = Reference count
box-field-reference-id = Reference ID
box-field-reference-track-id = Reference track
box-field-reference-type = References a sidx
box-field-referenced-size = Referenced size
box-field-roll-distance = Roll distance
box-field-rpu-present-flag = RPU present
box-field-sample-composition-time-offset = Composition time offset
box-field-sample-count = Sample count
box-field-sample-delta = Sample delta
box-field-sample-depends-on = Depends on other samples
box-field-sample-description-index = Sample description index
box-field-sample-duration = Duration
box-field-sample-flags = Flags
box-field-sample-has-redundancy = Redundant coding
box-field-sample-info-size = Sample information size
box-field-sample-is-depended-on = Depended on by other samples
box-field-sample-number = Sample number
box-field-sample-offset = Composition offset
box-field-sample-rate = Sample rate
box-field-sample-size = Sample size
box-field-samples-per-chunk = Samples per chunk
box-field-sampling-frequency = Sampling frequency
box-field-sap-delta-time = SAP delta time
box-field-sap-type = SAP type
box-field-scheme-id-uri = Scheme URI
box-field-scheme-type = Scheme type
box-field-scheme-uri = Scheme URI
box-field-scheme-version = Scheme version
box-field-segment-duration = Segment duration
box-field-seq-level-idx-0 = Sequence level
box-field-seq-profile = Sequence profile
box-field-seq-tier-0 = Sequence tier
box-field-sequence-number = Sequence number
box-field-set = Parameter set
box-field-size = Size
box-field-skip-byte-block = Clear blocks in pattern
box-field-starts-with-sap = Starts with SAP
box-field-sub-track-id = Sub-track
box-field-subsample-count = Subsample count
box-field-subsamples = Subsamples
box-field-subsegment-count = Subsegment count
box-field-subsegment-duration = Subsegment duration
box-field-system-id = Protection system
box-field-temporal-layer-id = Temporal layer
box-field-text = Text
box-field-time = Time
box-field-timecode-flags = Timecode flags
box-field-timescale = Timescale
box-field-tl-profile-idc = Layer profile
box-field-tl-profile-space = Layer profile space
box-field-tl-tier-flag = Layer high tier
box-field-track-id = Track ID
box-field-traf-number = Traf number
box-field-transfer-characteristics = Transfer characteristics
box-field-trun-number = Trun number
box-field-twelve-bit = Twelve bit
box-field-v-spacing = Vertical spacing
box-field-value = Value
box-field-version = Version
box-field-vert-off-d = Vertical offset (denominator)
box-field-vert-off-n = Vertical offset (numerator)
box-field-vert-resolution = Vertical resolution (16.16)
box-field-video-full-range-flag = Full range
box-field-volume = Volume (8.8)
box-field-white-point-x = White point, x
box-field-white-point-y = White point, y
box-field-width = Width
box-field-width-fraction = Width, fractional part (1/65536)

## MP4 box tree notes (engine, Task 17)
box-note-brands = brands { $brands }
box-note-track = track { $id }
box-note-samples = { $count ->
    [one] { $count } sample
   *[other] { $count } samples
}
box-note-entries = { $count ->
    [one] { $count } entry
   *[other] { $count } entries
}
box-note-sequence = sequence { $sequence }
box-note-cut = Box reading cut short (end of file or read limit): some fields or entries are missing.
box-note-invalid-count = Entry count that the box size cannot hold: the table is not read.
box-field-tfdt-expected = expected { $expected } (difference { $delta })
box-field-sequence-previous = previous { $previous }
box-field-cut = Reading cut short
box-field-invalid-count = Invalid entry count

# Box tree, Boxes tab, MP4 report position (M8b, Task 19, BoxTree.dc.html)
tab-boxes = Boxes
tab-boxes-tip = ISO BMFF box tree (MP4RA), paged tables, bytes and file map
stream-head-track = track { $id }
transport-mp4-events = Events
transport-mp4-events-variant-tip = Events found (emsg, emib) and those of the variant's manifest
report-pos-box = { $path } @ { $offset }
report-pos-box-segment = seg. { $number } + { $offset }
report-pos-box-fragment = fragment { $number } + { $offset }
report-pos-box-tip = Open box { $path } (offset { $offset })
report-pos-box-segment-tip = Open box { $path } of segment { $number } (offset { $offset } in the segment)
report-pos-box-fragment-tip = Open box { $path } of fragment { $number } (offset { $offset } in the fragment)
shortcuts-group-boxes = Boxes view
shortcuts-boxes-goto = Go to an offset or a time
shortcuts-boxes-fold = Collapse the box, or go to its parent
shortcuts-boxes-unfold = Expand the box, or go to its first child
shortcuts-boxes-image = Go to the picture of the table's active row
key-page-up = PgUp
key-page-down = PgDn
key-enter = Enter
box-tools = Box tree tools
box-search = Search a box type
box-search-ph = type: trun, emsg, stsz…
box-search-tip = Search a box type (4CC) in the whole file. Enter: next, Shift+Enter: previous
box-search-prev = Previous match
box-search-prev-tip = Previous match
box-search-next = Next match
box-search-next-tip = Next match
box-only = Only boxes with a message
box-only-tip = Keep in the tree and the search only the boxes a report message points to
box-goto = Go to
box-goto-tip = Go to an offset (0x… or decimal) or, for a fragmented file, to a time hh:mm:ss
box-goto-offset-tip = Go to an offset (0x… or decimal)
box-goto-ph = 0x… or hh:mm:ss
box-goto-ph-offset = 0x… or decimal
box-goto-none = No box at this place
box-goto-invalid = Enter an offset (0x… or decimal) or a time hh:mm:ss
box-goto-invalid-offset = Enter an offset (0x… or decimal)
box-goto-time-unfragmented = A time only applies to a fragmented file: enter an offset (0x… or decimal)
box-crumb = Path of the selected box
box-tree = Boxes
box-detail = Box detail
box-none = Select a box to show its detail.
box-col-box = Box
box-col-offset = Offset
box-col-offset-tip = Offset of the box's first byte (header included)
box-col-size = Size
box-col-size-tip = Box size in bytes, header included
box-size-bytes = { $size } bytes
box-lock = Encrypted (not an error)
box-event = Event
box-more = Read more
box-loading = Reading…
box-retry = Retry
box-legend = Box states
box-legend-decoded = No mark: decoded
box-state-recognized = bytes
box-state-recognized-head = Recognized, not decoded
box-state-recognized-tip = Registered type (MP4RA), content not decoded: bytes only
box-state-unknown = unknown
box-state-unknown-head = Unknown
box-state-unknown-tip = Type missing from the MP4RA registry for this parent: type, offset and size only
box-state-truncated = truncated
box-state-truncated-head = Truncated
box-state-truncated-tip = The box declares more bytes than the file holds
box-state-overflow = overflows
box-state-overflow-head = Overflows its parent
box-state-overflow-tip = The box goes past the end of its parent box
box-state-invalid = invalid
box-state-invalid-head = Invalid
box-state-invalid-tip = Remainder not readable as boxes: declared size below the header, or unreadable header
box-state-limit = limit
box-state-limit-head = Reading limit reached
box-state-limit-tip = Reading stopped at the depth or box count limit
box-state-decoded-head = Decoded
box-state-decoded-tip = Box decoded according to its standard
box-unregistered = not registered
box-message = See the message
box-message-tip = Open the report on the message placed on this box
box-meta-offset = Offset
box-meta-size = Size
box-meta-header = Header
box-meta-version = version
box-meta-flags = flags
box-meta-large = largesize
box-modes = Detail presentation
box-mode-fields = Fields
box-mode-fields-tip = Decoded fields, value and interpretation
box-mode-table = Table
box-mode-table-tip = Entries of the box's table, by pages of 200
box-mode-bytes = Bytes
box-mode-bytes-tip = Box bytes in hexadecimal, by pages of 4 KiB
box-no-fields = No decoded field.
box-field-col-name = Field
box-field-col-value = Value
box-field-col-note = Interpretation
box-pager = Table paging
box-page-prev = Previous page
box-page-prev-tip = Previous page
box-page-next = Next page
box-page-next-tip = Next page
box-table-range = entries { $first } – { $last } of { $total }
box-jump = Go to entry
box-table-entry = No.
box-table-image = Picture
box-table-image-tip = Go to this picture
box-bytes-pager = Byte paging
box-bytes-prev = Previous bytes
box-bytes-next = Next bytes
box-bytes-page = Page { $page } of { $pages }
box-bytes-per-page = 4 KiB per page
box-bytes-title = Box bytes
box-bytes-summary = from { $first } · { $header }-byte header highlighted
box-bytes-legend = Addresses: offsets in the file or the segment
box-g4 = Edit list
box-g4-sub = elst · media time → presentation time
box-g4-span = { $from } → { $to }
box-g4-media = Media time (mdhd, { $timescale })
box-g4-media-plain = Media time
box-g4-pres = Presentation time (movie)
box-g4-skip = media_time { $time }: { $n ->
    [one] { $count } picture decoded, not presented
   *[other] { $count } pictures decoded, not presented
}
box-g4-skip-time = media_time { $time }: { $ms } ms not presented
box-g4-alt = Media starts { $ms } ms before presentation: { $n ->
    [one] the first picture is decoded but not shown.
   *[other] the first { $count } pictures are decoded but not shown.
}
box-g4-alt-plain = Edit list: { $n ->
    [one] { $count } entry
   *[other] { $count } entries
}
box-group-time = { $from } – { $to } · fragments { $first } – { $last }
box-group-count = fragments { $first } – { $last }
box-group-tip = Group of fragments: its boxes are read on opening
box-group-fragments = { $count ->
    [one] { $n } fragment
   *[other] { $n } fragments
}

## Byte map (G1) and track interleaving (G2) of the Boxes tab (M8b)
boxmap-title = Byte map
boxmap-fold = Fold the map
boxmap-unfold = Unfold the map
boxmap-fold-tip = Fold or unfold the map (the choice is kept)
boxmap-file = { $name } · { $size }
boxmap-scale = mdat on a compressed scale
boxmap-scale-tip = The mdat gets a fixed width, otherwise it would crush everything else; small boxes get a minimum width. Offsets stay exact.
boxmap-fam-tip = Box family: same colour in the tree and on the map
boxmap-fam-file = File
boxmap-fam-meta = Movie, metadata
boxmap-fam-track = Track, tables
boxmap-fam-frag = Fragment
boxmap-fam-media = Data
boxmap-fam-event = Event
boxmap-fam-protect = Protection
boxmap-fam-none = Other
boxmap-cell-tip = { $kind } · { $offset } · { $size } bytes — click: select in the tree
boxmap-cell-tip-compressed = { $kind } · { $offset } · { $size } bytes · compressed scale — click: select in the tree
boxmap-led = { $kind }: report message
boxmap-evt = { $kind }: { $count ->
    [one] { $n } event
   *[other] { $n } events
}
boxmap-truncated = Partial map: levels cut at { $n } boxes
boxmap-truncated-tip = The engine returns at most { $n } boxes per level; the next ones are not drawn.
boxmap-loading = Reading the map…
boxmap-error = Map unavailable: { $reason }
boxmap-note-decoded = Decoded
boxmap-note-recognized = Recognized, not decoded
boxmap-note-unknown = Unknown
boxmap-note-fault = Truncated or overflowing
boxmap-g2 = Track interleaving in mdat
boxmap-g2-sub = stco + stsc · { $slice } s slices · each track’s share of bytes
boxmap-g2-track = Track { $id }
boxmap-g2-slice-tip = { $from } – { $to } · { $parts }
boxmap-g2-slice-empty = { $from } – { $to } · no chunk
boxmap-g2-part = track { $id }: { $size }
boxmap-g2-truncated = Partial interleaving: slices or tracks cut, or unreadable table
boxmap-g2-none = No chunk in the tables
shortcuts-boxes-map = Fold or unfold the byte map

## Fragment timeline (G3) of an fMP4's Segments tab (M8b)
frag-timeline-title = Fragment timeline
frag-timeline-sub = tfdt and duration of each moof, in decoding time · { $count ->
    [one] { $n } fragment
   *[other] { $n } fragments
}
frag-timeline-sub-dash = tfdt and duration of each moof, placed in the presentation · { $count ->
    [one] { $n } fragment
   *[other] { $n } fragments
}
frag-timeline-fold = Fold the timeline
frag-timeline-unfold = Unfold the timeline
frag-timeline-fold-tip = Fold or unfold the fragment timeline (the choice is kept)
frag-timeline-gaps = { $count ->
    [one] { $n } gap
   *[other] { $n } gaps
}
frag-timeline-overlaps = { $count ->
    [one] { $n } overlap
   *[other] { $n } overlaps
}
frag-timeline-track = Track { $id }
frag-timeline-alt = Fragment timeline in decoding time: one block per fragment, gaps and overlaps in red
frag-timeline-frag-tip = Fragment { $frag } · tfdt { $start } · duration { $dur }
frag-timeline-seg-tip = Segment { $seg }
frag-timeline-recon = reconstructed segment
frag-timeline-gap-tip = { $ms } ms gap before fragment { $frag }
frag-timeline-overlap-tip = { $ms } ms overlap before fragment { $frag }
frag-timeline-rap = Access point
frag-timeline-sidx = Referenced by a sidx
frag-timeline-emsg = { $count ->
    [one] { $n } emsg message
   *[other] { $n } emsg messages
}
frag-timeline-agg-tip = { $n } aggregated fragments · { $from } – { $to } · gaps: { $gaps } · overlaps: { $overlaps } · emsg: { $emsg }
frag-timeline-aggregated = Beyond { $n } blocks, fragments are aggregated
frag-timeline-leg-frag = Fragment
frag-timeline-leg-recon = Reconstructed
frag-timeline-leg-rap = Access point
frag-timeline-leg-emsg = emsg
frag-timeline-leg-fault = Gap or overlap
frag-timeline-undated = { $count ->
    [one] { $n } fragment without tfdt, not placed
   *[other] { $n } fragments without tfdt, not placed
}
frag-timeline-none = No dated fragment
frag-timeline-loading = Reading the timeline…
frag-timeline-error = Timeline unavailable: { $reason }

## Lone fMP4 fragment (M8b, UI.MP4.FRAG.01, FragmentInit.dc.html)
frag-init-title = No picture: initialization segment missing
frag-init-body = { $name } is an fMP4 fragment without moov. The codec and its parameters (stsd, avcC) live in the variant’s initialization segment: without it, pictures cannot be decoded.
frag-init-still = Already available
frag-init-still-boxes = Box tree and fields (Boxes tab)
frag-init-still-events = { $count ->
    [0] No emsg event
    [one] 1 emsg event
   *[other] { $n } emsg events
}
frag-init-still-events-any = emsg and emib events (Boxes tab)
frag-init-still-samples = { $count ->
    [one] tfdt timestamp and 1 sample (trun)
   *[other] tfdt timestamp and { $n } samples (trun)
}
frag-init-still-samples-any = tfdt timestamp and samples (trun)
frag-init-not-yet = Pictures, syntax and bitrates: once it is set
frag-init-found = Initialization segment found in the same folder
frag-init-remembered = Remembered for fragments in this folder
frag-init-none = No initialization segment found in the fragment’s folder
frag-init-searching = Looking for an initialization segment in the folder…
frag-init-use = Use { $name }
frag-init-use-tip = Associate this initialization segment and decode the fragment (Enter)
frag-init-pick = Choose a file or a URL…
frag-init-pick-tip = Set another initialization segment (Ctrl+I)
frag-init-field = Path or URL of the initialization segment
frag-init-field-placeholder = /home/demo/init.mp4 or https://…/init.mp4
frag-init-browse = Browse…
frag-init-browse-tip = Choose the initialization segment file
frag-init-submit = Use this segment
frag-init-submit-tip = Set this path or URL as the initialization segment (Enter in the field)
frag-init-remote-refused = A fragment read over the network can only use an HTTP or HTTPS initialization segment ({ $url }): the fragment stays open.
frag-init-hint = Set initialization segment: Ctrl+I · the choice is remembered for fragments in this folder
frag-init-thumbs-sub = This fragment has no moov: the decoder knows neither the codec nor its parameters.
frag-init-designate = Set initialization segment…
frag-init-designate-tip = Choose a file or a URL; the segment found in the same folder is suggested when present
shortcuts-frag-init = Set the initialization segment of a lone fragment
shortcuts-frag-init-use = Use the suggested initialization segment (lone fragment)

## Analysis banner status line, nothing to propose (Ruling 41)
analysis-status-running = Analyses running: { $kinds }
analysis-status-done = Analyses finished: { $kinds }
analysis-status-stopped = Analyses interrupted: { $kinds }
analysis-status-later = Analyses not started: Analysis menu, or Transport and Syntax views
analysis-status-waiting = Analyses: proposed or started at the end of indexing
analysis-status-auto-hw = started automatically (VA-API hardware decoding)
analysis-status-auto-always = always started (settings)
analysis-status-sep = { " · " }
analysis-status-buffers-tab = buffers: checked when the Timing tab is opened
analysis-kind-manifest = manifest
frag-init-remote = Fragment read over the network: set the URL of its initialization segment (no search in its folder)
frag-init-use-remembered = Use { $name } (remembered)
frag-init-use-remembered-tip = Associate the initialization segment remembered for fragments in this folder
analysis-status-starting = Analyses being started

## Download, then open (M8c, NET.DL.01, NET.DL.02; no mockup, Ruling 4)

open-url-download = Download, then open
open-url-download-tip = Optional: unchecked, the URL opens directly from the server. Checked, the resource is first copied locally, then opened as a local file; an HLS playlist (.m3u8) or a DASH MPD (.mpd) is copied with its segments (offline analysis, a frozen state of a live stream)
open-url-dest = Save to
open-url-dest-workspace = Workspace
open-url-dest-workspace-tip = In the workspace: counted in its maximum size, deleted by “Empty the workspace”
open-url-dest-downloads = Downloads folder
open-url-dest-downloads-tip = In your Downloads folder (XDG_DOWNLOAD_DIR), kept; a single file never overwrites an existing one, an HLS or DASH copy has its own folder
open-url-download-go-tip = Download, then open (Enter)
open-url-direct-warn = Opened directly from the server. Check “Download, then open” for a local copy (offline analysis, a frozen state of a live stream).
download-title = Download
download-title-hls = HLS local copy
download-title-dash = DASH local copy
download-starting = Starting the download…
download-bar = Download progress
download-progress = { $received } received of { $total }
download-progress-estimate = { $received } received of { $total } estimated
download-progress-unknown = { $received } received (size unknown)
download-files = Files: { $done } of { $total }
download-files-unknown = Files: { $done }
download-rate = Rate: { $rate }/s
download-cancel = Cancel
download-cancel-tip = Stop the download: the partial file is deleted; a local copy keeps its complete files, which a new run skips (Esc)
download-taken-over = Application open in another tab.
download-cancel-lost = The cancellation was not confirmed: the download may still be running in the engine. { $state ->
    [taken-over] To take over again, close this window, then “Resume here” in the status bar.
    [down] To restore the link, close this window, then “Reconnect” in the status bar.
   *[other] {""}
}
download-live = { $kind ->
    [dash] Live MPD
   *[hls] Live playlist
}: the copy is a snapshot of the segments listed at download time; the rest of the live stream is not copied.
download-finished = { $n ->
    [one] Copy finished: { $count } file, { $bytes }. The local manifest is opening.
   *[other] Copy finished: { $count } files, { $bytes }. The local manifest is opening.
}
download-online = { $n ->
    [one] { $count } Representation of the copy is read online: the copy is not fully offline.
   *[other] { $count } Representations of the copy are read online: the copy is not fully offline.
}
download-replaced = { $n ->
    [one] { $count } file from a previous copy replaced: its size changed on the server.
   *[other] { $count } files from a previous copy replaced: their size changed on the server.
}
download-repaired = { $n ->
    [one] { $count } damaged file of the copy replaced: it had changed since the copy.
   *[other] { $count } damaged files of the copy replaced: they had changed since the copy.
}
download-unverified = { $n ->
    [one] { $count } file from a previous copy kept unchecked: the server’s responses do not tell whether it is up to date.
   *[other] { $count } files from a previous copy kept unchecked: the server’s responses do not tell whether they are up to date.
}
download-missing = { $count ->
    [one] { $count } missing resource, kept missing in the copy:
   *[other] { $count } missing resources, kept missing in the copy:
}
download-missing-or-damaged = { $count ->
    [one] { $count } missing or damaged resource, not received:
   *[other] { $count } missing or damaged resources, not received:
}
download-missing-kept = { $cause }; the file already in the copy is kept, start the same copy again to retry
download-missing-more = { $n ->
    [one] and { $count } other
   *[other] and { $count } others
}
download-missing-list = Resources missing from the copy
download-missing-refused = Refused or unresolvable URI: { $uri }
download-cause-refused = refused (local file, outside the server, too long or unresolvable)
download-cause-unreachable = unreachable
download-cause-protocol = invalid or incomplete server response
download-cause-status = HTTP status { $status }
download-cause-too-large = too large (over { $limit })
download-cause-not-media = not media (playlist, MPD or error page)
download-cause-name-collision = local name already taken by another resource
download-cause-unwritable = could not be written
download-cause-link = not written: “{ $path }” is a symbolic link { $outside ->
    [yes] that leads outside the destination folder
   *[no] that the copy does not follow
}
download-cause-occupied = not written: “{ $path }” already exists and was not replaced: nothing proves that the copy wrote it; delete or move it, then start the copy again to receive it
download-cause-unreadable = unreadable manifest
download-cause-uncopiable = Representation impossible to copy: its addresses cannot be computed, or no rewritten MPD can designate them
download-cause-mount = not written: “{ $path }” is another disk, mounted inside the copy
download-close = Close
download-close-tip = Close (Esc); the copy stays open
download-folder = Folder of the copy:
download-foreign = Files found in the folder of the copy but not part of it; they were not touched:
hls-copy-title = HLS local copy
hls-copy-dest-workspace = Destination: workspace
hls-copy-dest-downloads = Destination: Downloads folder
copy-folder-new = A folder will be created for this copy in the chosen destination; it will hold all the files:
copy-folder-resumed = A copy of this address already exists; it will be completed in its folder:
copy-resumed-space = The estimate ({ $estimate }) covers the whole choice and exceeds the free space ({ $free }); what is already copied is not copied again, and what this copy lacks is completed. Space is checked at launch.
copy-risk-ampersand = The path contains “&”: FFmpeg, and the players that use it, may read a neighbouring folder instead of this copy. The copy is still possible.
copy-risk-dollars = The path contains “$$”: FFmpeg, and the players that use it, may read a neighbouring folder instead of this copy. The copy is still possible.
hls-copy-pending = Reading the master and playlists… (up to one minute)
hls-copy-variants = Variants
hls-copy-all = All variants
hls-copy-all-tip = Check or uncheck all variants
hls-copy-variant = Variant { $rank }
hls-copy-variant-rate-unknown = bandwidth not declared
hls-copy-variant-duration-unknown = unknown duration
hls-copy-variant-size-unknown = unknown size
hls-copy-audio = Audio renditions (EXT-X-MEDIA)
hls-copy-audio-tip = Also copy the audio renditions of the groups of the chosen variants
hls-copy-iframe = I-frame playlists (EXT-X-I-FRAME-STREAM-INF)
hls-copy-iframe-tip = Also copy the I-frame playlists of the master
hls-copy-estimate = Estimate: { $estimate } (declared bandwidth × duration) · free space: { $free }
hls-copy-estimate-unknown = Unknown estimate (bandwidth or duration not declared) · free space: { $free }; space is checked during the copy
hls-copy-estimating = Estimating the size…
hls-copy-too-large = Not enough space: the estimate ({ $estimate }) exceeds the free space ({ $free }) at the destination. Choose fewer variants, or the other destination.
hls-copy-none = Check at least one variant.
hls-copy-live = Live playlist: the copy will be a snapshot of the segments listed at download time; the rest of the live stream is not copied.
hls-copy-start = Download
hls-copy-start-tip = Copy the chosen playlists and segments, then open the local manifest
hls-copy-cancel-tip = Esc
hls-copy-close = Close
hls-copy-close-tip = Close (Esc)
dash-copy-title = DASH local copy
dash-copy-pending = Reading the MPD… (up to one minute)
dash-copy-reps = Representations
dash-copy-all = All Representations of the list
dash-copy-all-tip = Check or uncheck every Representation of the list
dash-copy-set = Period { $period } · AdaptationSet { $aset } · { $kind ->
    [video] video
   *[other] other content
}
dash-copy-audio = Audio ({ $count })
dash-copy-audio-tip = Also copy every audio Representation of the MPD
dash-copy-text = Subtitles ({ $count })
dash-copy-text-tip = Also copy every text Representation of the MPD
dash-copy-images = Thumbnails ({ $count })
dash-copy-images-tip = Also copy every image Representation of the MPD
dash-copy-too-large = Not enough space: the estimate ({ $estimate }) exceeds the free space ({ $free }) at the destination. Choose fewer Representations, or the other destination.
dash-copy-none = Check at least one Representation or option.
dash-copy-live = Live MPD: the copy will be a snapshot of the segments available at download time; the rest of the live stream is not copied.
dash-copy-online = { $n ->
    [one] { $count } chosen Representation will be read online (an address the copy cannot make local): the copy will not be fully readable offline.
   *[other] { $count } chosen Representations will be read online (addresses the copy cannot make local): the copy will not be fully readable offline.
}
dash-copy-added = { $n ->
    [one] { $count } Representation added: a checked Representation depends on it.
   *[other] { $count } Representations added: checked Representations depend on them.
}
dash-copy-partial = { $n ->
    [one] { $count } Representation not chosen will not be copied; the copy will report it when opened.
   *[other] { $count } Representations not chosen will not be copied; the copy will report them when opened.
}
dash-copy-xlinks = { $n ->
    [one] { $count } xlink element is neither resolved nor copied.
   *[other] { $count } xlink elements are neither resolved nor copied.
}
dash-copy-start-tip = Copy the MPD and the chosen segments, then open the local MPD
recent-origin = Downloaded from { $url }

## Tree of an MPD (M8d, UI.DASH.TREE.01); Period, AdaptationSet and Representation are not translated
tree-dash-periods = { $n ->
    [one] { $count } Period
   *[other] { $count } Periods
}
tree-dash-sets = { $n ->
    [one] { $count } AdaptationSet
   *[other] { $count } AdaptationSets
}
tree-dash-reps = { $n ->
    [one] { $count } Representation
   *[other] { $count } Representations
}
tree-dash-events = { $n ->
    [one] { $count } Event
   *[other] { $count } Events
}
tree-dash-duration = duration { $duration }
tree-dash-folded = folded
tree-dash-content-video = video
tree-dash-content-audio = audio
tree-dash-content-text = text
tree-dash-content-image = image
tree-dash-content-other = other
tree-dash-segments-pending = segments to read
tree-dash-segments-computed = { $n ->
    [one] { $count } computed segment
   *[other] { $count } computed segments
}
tree-dash-segments-listed = { $n ->
    [one] { $count } listed segment
   *[other] { $count } listed segments
}
tree-dash-segments-computed-window = { $n ->
    [one] { $count } computed segment in the window
   *[other] { $count } computed segments in the window
}
tree-dash-segments-listed-window = { $n ->
    [one] { $count } listed segment in the window
   *[other] { $count } listed segments in the window
}
tree-dash-live-tip = Live content (MPD@type="dynamic"): segments of the window at opening time
tree-dash-protected = Protected
tree-dash-protected-tip = Protected content: reported, never decrypted
tree-dash-analyzed = analyzed
tree-dash-analyzed-tip = Analyzed Representation
tree-dash-analyze = Analyze this Representation
tree-dash-analyze-tip = Index this Representation and show it in the views (replaces the analyzed one)
tree-dash-analyze-audio-tip = Open the segment table and events of this Representation, without picture view (audio analysis with M9)
tree-dash-pending-tip = Analysis requested: it starts when the Representation is ready
tree-dash-error = Unreachable Representation: { $reason }
tree-dash-col-id-tip = Identifier: PID, track_ID or @id
status-format-dash-tip = MPEG-DASH manifest: MPD@type and number of Periods

## Variants tab of an MPD (M8d)
variants-dash-title = Representations summary
variants-dash-reps = { $n ->
    [one] { $count } analyzable Representation
   *[other] { $count } analyzable Representations
}
variants-dash-segments = { $n ->
    [one] { $count } segment
   *[other] { $count } segments
}
variants-dash-segments-window = { $n ->
    [one] { $count } segment in the window
   *[other] { $count } segments in the window
}
variants-dash-protected = protected
variants-dash-analyze-tip = Analyze this Representation: thumbnails, views and report (double-click on the row)
variants-dash-m9-tip = Audio analysis comes with M9. Segment table and events: “Analyze this Representation” in the tree
variants-dash-align-tip = Segment starts compared with the base Representation of the same AdaptationSet
variants-dash-align-beyond = beyond the strip
variants-dash-align-out-tip = { $variant }: { $n ->
    [one] 1 segment out of tolerance
   *[other] { $n } segments out of tolerance
}, worst offset { $offset }{ $at ->
    [none] { "" }
   *[other] { " " }({ $at })
}
variants-dash-align-window = Strip: first { $count } segments out of { $total }
variants-dash-foot = Double-click a row or “Analyze” to analyze the Representation. The segments of a live MPD are those of its window at opening time.
dlg-manifest-title = Manifest refused

## Segments, report and position bar of an MPD (M8d)
seg-origin-computed = computed
seg-computed-summary = { $n ->
    [one] { $count } computed segment · $Number$ { $first }
   *[other] { $count } computed segments · $Number$ { $first } to { $last }
}
seg-computed-summary-time = { $n ->
    [one] { $count } computed segment · $Time$ { $first }
   *[other] { $count } computed segments · $Time$ { $first } to { $last }
}
seg-dash-period-segments = { $period }: { $segments }
seg-events-manifest = { $count } manifest
seg-dash-rank = no. { $n }
seg-dash-table = Segment table of the Representation
seg-dash-sub-segments-tip = Segment table of the analyzed Representation
seg-dash-sub-events-tip = Events of the MPD EventStreams and of the segments (emsg)
seg-dash-sub-alignment-tip = Segment starts of each Representation, compared with the base of its AdaptationSet
seg-dash-col-n-tip = Rank in the table, all Periods together
seg-dash-col-seq-tip = Period, then the $Number$ of the segment, else its $Time$; “—” for a segment taken from an index (sidx)
seg-dash-col-origin-tip = Computed: from a SegmentTemplate; listed: SegmentList or index (sidx); reconstructed: found on the server, outside the live window
seg-dash-col-start-tip = Start within the presentation
seg-dash-col-duration-tip = Duration declared by the MPD or the index, or “≈” measured on the PTS
seg-dash-col-events-tip = Number of events in the segment; “manifest”: from an EventStream of the MPD
ev-dash-table = Events of the Representation
ev-dash-none = No event found
ev-dash-col-origin-tip = Manifest: Event of an EventStream of the MPD; segment: emsg box
ev-dash-col-time-tip = Time within the presentation, or “not placed”
ev-dash-col-frame-tip = Picture (decode order) at the time of the event
al-dash-hint = Each Representation is compared with the base of its AdaptationSet
al-dash-cell-tip = Segment { $segment }, { $variant }: start { $start }, offset { $offset }
al-dash-cell-out-tip = Segment { $segment }, { $variant }: { $offset } from the base Representation ({ $base }), out of tolerance ({ $tolerance })
al-dash-cell-none-tip = Segment { $segment }, { $variant }: start not measured
al-dash-prev = Previous segments
al-dash-next = Next segments
al-dash-none = No segment measured yet
seg-dash-index-failed = The index (sidx) of this Representation could not be read; its segments are unknown, the cause is in the report
al-dash-index-failed = unreadable index
al-dash-nothing = nothing to compare
al-dash-unreachable = Representation unreachable
variants-dash-align-base-tip = Base Representation of its AdaptationSet
variants-dash-align-alone-tip = Only measurable Representation of its AdaptationSet: nothing to compare
data-seg-dash-seq-tip = Period, then the $Number$ of the segment, else its $Time$
data-seg-dash-origin-tip = Computed: from a SegmentTemplate. Listed: SegmentList or index (sidx). Reconstructed: found on the server, outside the live window
data-seg-dash-duration-tip = Duration declared by the MPD or the index, or “≈” measured on the PTS
tr-seg-origin-computed-tip = Segment origin: computed from a SegmentTemplate of the MPD
bar-period-tip = Thick marks: start of a Period
report-pos-dash = { $path }, line { $line } of the MPD: open the Manifest view on this element

## Manifest view of an MPD (M8d)
manifest-show-computed = Show computed segments
manifest-show-computed-tip = Inserts the computed segments of the Representation selected in the tree below their element, as unnumbered synthetic lines. Unchecked: exact MPD received.
manifest-computed-tip = Synthetic line: segment computed from a SegmentTemplate, not in the text of the MPD (unnumbered)
manifest-computed-more = { $count } more — show next
manifest-computed-capped = calculation stopped at this limit
manifest-computed-choose = Computed segments: select a Representation in the tree
manifest-computed-other = Computed segments: video and audio Representations only
manifest-dash-text = Text of the MPD
manifest-dash-text-tip = Arrows, Page Up/Down, Home and End to browse; ← and →: collapse and expand the element; Enter on a line with messages: see them in the report
manifest-dash-copy-tip = Copy the text of the MPD, URL credentials included, without the computed segments; line endings normalized (LF)
manifest-dash-fold-tip = Collapse or expand the element (← and →)
manifest-dash-folded = { $n ->
    [one] { $count } collapsed line
   *[other] { $count } collapsed lines
}. Click: expand
manifest-dash-count-errors = { $n ->
    [0] no error
    [one] { $count } error
   *[other] { $count } errors
} on the lines of the MPD
manifest-dash-count-warnings = { $n ->
    [0] no warning
    [one] { $count } warning
   *[other] { $count } warnings
} on the lines of the MPD
manifest-dash-count-infos = { $n ->
    [0] no information
    [one] { $count } information message
   *[other] { $count } information messages
} on the lines of the MPD
tab-manifest-dash-tip = Text of the MPD with messages in the margin and computed segments
data-man-live-dash = Live (type="dynamic")
data-man-vod-dash = Static (type="static")
data-man-url-dash-tip = MPD URL, credentials included
data-man-video-reps = Video Representations
data-man-video-reps-tip = Video Representations of the MPD, all Periods together, including the unreachable ones
data-man-reps-value = { $count }{ $unreachable ->
    [0] {""}
    [one] {" · 1 unreachable"}
   *[other] {" · "}{ $failed } unreachable
}
data-man-audio-reps = Audio Representations
data-man-audio-reps-tip = Audio Representations of the MPD, all Periods together
data-man-encryption-dash-tip = ContentProtection descriptors of the MPD
data-man-encrypted-dash = protected (ContentProtection)
data-man-type-dash-tip = Live: MPD of type dynamic, reloaded by players; static: MPD of type static

## Plain video sheet (UI.SHEET.01, UI.SHEET.03, UI.SHEET.04)

sheet-title = Plain sheet of the video
sheet-head = Video and sequence of the sheet
sheet-video = Video stream
sheet-video-tip = Video described by the sheet
sheet-track = track { $n }
sheet-sequence = Sequence
sheet-sequence-previous = Previous sequence
sheet-sequence-next = Next sequence
sheet-sequence-tip = Run of pictures coded with the same parameters; the sheet follows the current picture
sheet-sequence-truncated-tip = The stream has more sequences: only the first ones are listed
sheet-sequence-range = pictures { $first } – { $last } (decoding order)
sheet-dvb-off = DVB: off
sheet-dvb-on = DVB: on
sheet-dvb-tip = DVB rules (ETSI TS 101 154): judged or not by this check, otherwise as set in the settings. No effect outside a TS
sheet-summary = Report messages
sheet-summary-tip = Conformance messages of the report (standards only), over the whole video, then rows still pending in this sequence
sheet-errors = { $n ->
    [one] error
   *[other] errors
}
sheet-warnings = { $n ->
    [one] warning
   *[other] warnings
}
sheet-unchecked = not checked yet
sheet-loading = Preparing the sheet
sheet-col-label = Parameter
sheet-col-value = Value
sheet-col-raw = Raw value
sheet-col-verdict = Verdict
sheet-col-actions = Go to
sheet-fold-tip = Fold or unfold this theme
sheet-rows = { $n ->
    [one] { $n } row
   *[other] { $n } rows
}
sheet-rows-error = { $n } in error
sheet-rows-warning = { $n } with a warning
sheet-rows-pending = { $n } pending
sheet-foot = Raw value and reason of the verdict: on hover or focus · Enter: go to the field · Ctrl+Enter: go to the message
sheet-theme-image = Picture
sheet-theme-rate = Frame rate
sheet-theme-coding = Coding
sheet-theme-colour = Colour
sheet-theme-hdr = HDR
sheet-theme-access = Access
sheet-theme-bitrate = Bit rate
sheet-fact-size = Size
sheet-fact-scan = Scan
sheet-fact-aspect = Aspect ratio
sheet-fact-crop = Cropping
sheet-fact-frame-rate = Picture rate
sheet-fact-pic-struct = Picture structure
sheet-fact-output-order = Output order
sheet-fact-profile = Profile
sheet-fact-level = Level
sheet-fact-tier-level = Tier · level
sheet-fact-chroma = Chroma format
sheet-fact-bit-depth = Bit depth
sheet-fact-entropy = Entropy coding
sheet-fact-references = References
sheet-fact-tiles = Tiles
sheet-fact-primaries = Primaries
sheet-fact-transfer = Transfer
sheet-fact-matrix = Matrix
sheet-fact-range = Range
sheet-fact-chroma-loc = Chroma location
sheet-fact-hdr-nature = Kind
sheet-fact-mastering = Mastering display
sheet-fact-content-light = Content light
sheet-fact-dynamic-hdr = Dynamic HDR
sheet-fact-rap-interval = Access interval
sheet-fact-random-access = Access indicator
sheet-fact-delimiters = Delimiters (AUD)
sheet-fact-bitrate = Bit rate and buffer
sheet-verdict-ok = compliant
sheet-verdict-warning = warning
sheet-verdict-error = error
sheet-verdict-pending = pending
sheet-verdict-na = not applicable
sheet-verdict-undeclared = not declared
sheet-undeclared-long = The stream does not declare this value.
sheet-fault-long = The report message gives the rule and the faulty value.
sheet-message = Message
sheet-field = Field
sheet-message-tip = Go to the first message of this row in the report
sheet-message-none-tip = No report message about this row
sheet-message-muted-tip = The messages of this row are muted in the report
sheet-field-tip = Show { $field } in the raw view
sheet-raw-measured = measured on the stream
sheet-raw-implied = set by the standard, no field
sheet-raw-seen = derived from the units of the stream
sheet-v-absent = absent from the stream
sheet-v-unknown = unknown
sheet-v-unspecified = unspecified
sheet-v-none = none
sheet-v-not-measured = not measured
sheet-v-measure-pending = measurement awaiting the check
sheet-v-size = { $size } px
sheet-v-size-field = { $size } px (one field)
sheet-v-size-coded = coded { $size }
sheet-v-one-field = { $value } (one field)
sheet-v-progressive = progressive
sheet-v-interlaced = interlaced
sheet-v-scan-unknown = not told by the stream
sheet-coding-frames = whole frames
sheet-coding-frames-or-fields = frames or fields
sheet-coding-mbaff = MBAFF
sheet-coding-fields = one field per coded picture
sheet-pic-frame = whole frame
sheet-v-display-area = display area { $size }
sheet-v-crop-left = left { $px }
sheet-v-crop-right = right { $px }
sheet-v-crop-top = top { $px }
sheet-v-crop-bottom = bottom { $px }
sheet-v-fps = { $rate } fps
sheet-v-fields-rate = ({ $rate } fields/s)
sheet-v-fixed-rate = fixed rate
sheet-v-reserved = code { $code } (reserved)
sheet-v-no-reorder = no reordering
sheet-v-reorder = up to { $n ->
    [one] { $n } picture reordered
   *[other] { $n } pictures reordered
}
sheet-v-latency = max latency { $n ->
    [one] { $n } picture
   *[other] { $n } pictures
}
sheet-v-low-delay = low_delay, no B pictures
sheet-v-b-pictures = B pictures allowed
sheet-v-monochrome = monochrome
sheet-v-bits = { $n } bits
sheet-v-bits-two = luma { $luma } bits, chroma { $chroma } bits
sheet-v-transform-8x8 = 8 × 8 transform
sheet-v-refs = up to { $n ->
    [one] { $n } reference
   *[other] { $n } references
}
sheet-v-dpb = DPB { $n ->
    [one] { $n } picture
   *[other] { $n } pictures
}
sheet-v-no-tiles = single tile
sheet-v-preferred = preferred transfer { $transfer }
sheet-v-range-full = full
sheet-v-range-limited = limited
sheet-v-chroma-loc = type { $n }, { $place }
sheet-v-pq-bare = PQ without HDR10 metadata
sheet-v-dovi-profile = profile { $n }
sheet-v-dovi = profile { $profile }, level { $level }
sheet-v-other-primaries = other primaries
sheet-v-max = max { $value }
sheet-v-mean = average { $value }
sheet-v-one-access = single interval
sheet-v-indicator-on = set at the access points
sheet-v-indicator-off = not set at the access points
sheet-v-present = present
sheet-v-missing = missing
sheet-v-hrd-more = and { $n ->
    [one] { $n } other
   *[other] { $n } others
}
sheet-v-declared-rate = declared { $rate }
sheet-v-measured-max = measured max { $rate }
sheet-v-measured-pending = measured: pending
sheet-v-measured-none = bit rate not measured
sheet-banner = Compliance check of the video
sheet-launch = Launch the check
sheet-relaunch = Launch the check again
sheet-launch-tip = Reads the whole video to judge the pending rows and measure the bit rates
sheet-stop = Stop
sheet-stop-tip = Stops the check; it can be launched again
sheet-open-settings = Open the settings
sheet-open-settings-tip = Video compliance settings
sheet-wait-remote-media = Check not launched: remote content, it has to read the whole media again, which may download it.
sheet-wait-on-demand = Check not launched: analyses are set to “On demand”.
sheet-wait-software-decoding = Check not launched by itself: without hardware decoding, it would slow down navigation.
sheet-wait-conformance-off = Check not launched: its automatic launch is turned off in the settings.
sheet-wait-no-rule = No check: every compliance rule is turned off in the settings.
sheet-wait-index-incomplete = Check impossible: the indexing stopped before the end. Open the content again to index it in full.
sheet-wait-unknown = Check not launched.
sheet-pass-waiting = The check starts as soon as the running analyses leave room for it.
sheet-pass-waiting-index = The check starts by itself at the end of the indexing.
sheet-pass-running = Compliance check running: { $percent }%. The rows that depend on it are “pending”.
sheet-pass-cancelled = Check stopped at { $percent }%: the rest of the video is not judged.
sheet-pass-failed = Check failed at { $percent }%.
sheet-pass-failed-why = Check failed at { $percent }%: { $reason }
sheet-pending-off = check not launched
sheet-pending-no-rule = rules turned off
sheet-pending-index = incomplete indexing
sheet-pending-waiting = check not started yet
sheet-pending-waiting-long = The check is about to start; it will give the verdict of this row.
sheet-pending-running = check running
sheet-pending-running-long = Verdict at the end of the check.
sheet-pending-cancelled = check stopped
sheet-pending-cancelled-long = The check was stopped before it judged this row.
sheet-pending-failed = check failed
sheet-pending-failed-long = The check failed before it judged this row.
sheet-pending-where = To get it: “Launch the check”, at the top of the sheet.
sheet-pending-where-again = To get it: “Launch the check again”, at the top of the sheet.
sheet-note-partial = Data was lost in this sequence: HDR metadata missing here may exist in the stream.
sheet-note-doubtful = A loss may have corrupted the parameters read here: no rule judges them.
sheet-note-syntax = A row is at fault because of a message of the Syntax family of the report; the numbers above only count the Video family.
sheet-note-reread = The sheet could not be read again and may be out of date: { $reason }
sheet-no-video-yet = No video found so far: the indexing goes on
sheet-no-video = No video in this content
sheet-no-video-body = The sheet describes an H.264, HEVC or MPEG-2 video stream. The structure shows the streams that are present.
sheet-show-structure = Show the structure
sheet-show-structure-tip = Show the Structure panel
sheet-no-params = Active parameters unreadable
sheet-no-params-yet = The indexing has not found the parameters of this video yet
sheet-no-params-body = No readable SPS in the whole video: without it, neither size, profile nor frame rate is known.
sheet-no-params-mpeg2 = No readable sequence_header in the whole video: without it, neither size, profile nor frame rate is known.
sheet-no-params-index-stopped = The indexing stopped before it found the parameters of this video. Open the content again to index it in full.
sheet-unread-body = The parameters of this sequence could not be read: the sheet has nothing to show.
sheet-empty-launch = The check of the video may tell the cause in the report.
sheet-go-message = Go to the message
sheet-why-none = no rule judges it
sheet-why-none-long = No compliance rule applies to this value.
sheet-why-partial = { $why }, the rest without fault
sheet-why-partial-long = The intact pictures were checked and nothing was found.
sheet-why-no-limits = unknown limits
sheet-why-no-limits-long = This profile or level has no known limits to compare with.
sheet-why-no-rate = no declared rate
sheet-why-no-rate-long = The stream declares no frame rate, which this computation needs.
sheet-why-no-clock = no reliable clock
sheet-why-no-clock-long = The pictures have no decoding time and the declared rate is not reliable.
sheet-why-unplaced = pictures without a time
sheet-why-unplaced-long = Some pictures are not placed in time: the measurement would be wrong.
sheet-why-too-short = too few pictures in a row
sheet-why-too-short-long = The sequence does not have enough pictures in a row without a break for this measurement.
sheet-why-margin = too close to the limit
sheet-why-margin-long = The measurement is too close to the limit to claim that it is exceeded.
sheet-why-sets-lost = parameters lost
sheet-why-sets-lost-long = Parameter sets were lost and never came back.
sheet-why-boundaries = uncertain picture limits
sheet-why-boundaries-long = The stream (SVC, MVC or arbitrary slice order) does not tell where each picture starts.
sheet-why-pmt-changed = PMT changed
sheet-why-pmt-changed-long = The PMT changes during the sequence: there is no single descriptor to compare with.
sheet-why-no-descriptor = no descriptor to compare with
sheet-why-no-descriptor-long = The PMT has no video descriptor to compare with the stream, which is allowed.
sheet-why-sub-layers = partial descriptor
sheet-why-sub-layers-long = The PMT descriptor only describes some of the sub-layers of the stream.
sheet-why-undecided = profiles not comparable
sheet-why-undecided-long = Nothing tells whether the profile of the stream fits the one of the descriptor.
sheet-why-smaller-picture = depends on the display
sheet-why-smaller-picture-long = This size is only allowed if the picture is displayed smaller than the screen, which the stream does not tell.
sheet-why-out-of-scope = format outside the DVB rules
sheet-why-out-of-scope-long = The DVB rules that are checked do not describe this format.
sheet-why-no-access-point = no access point
sheet-why-no-access-point-long = No access point was read in the sequence.
sheet-why-no-indicator = unknown indicator
sheet-why-no-indicator-long = The random access indicator is unknown at every access point.
sheet-why-hlg-or-sdr = HLG or SDR, not told
sheet-why-hlg-or-sdr-long = Transfer 14 without an SEI fits both SDR and HLG: the stream does not tell which.
sheet-why-still-pictures = still pictures announced
sheet-why-still-pictures-long = The PMT announces still pictures: the frame rate is not mandated.
sheet-why-not-compared = nothing to compare
sheet-why-not-compared-long = Each picture starts a new order, or the video has only one: the rule does not apply here.
sheet-why-uncomparable = pictures not comparable
sheet-why-uncomparable-long = There were pictures to compare, but their PTS are all equal, or they do not reliably follow one another.
sheet-why-au-skipped = pictures unreadable or too large
sheet-why-au-skipped-long = The check skipped pictures that are unreadable or too large.
sheet-why-au-cut = pictures partly read
sheet-why-au-cut-long = Some pictures have too many units: the check only read part of them.
sheet-why-sequences-cut = too many sequences
sheet-why-sequences-cut-long = The video has more sequences than the check judges: this one is beyond the limit.
sheet-why-no-facts = no readable picture
sheet-why-no-facts-long = No picture of the sequence could be interpreted.
sheet-why-damaged = loss in the stream
sheet-why-damaged-long = Packets were lost in the sequence: the affected pictures are not judged.
sheet-why-start-lost = start of a picture lost
sheet-why-start-lost-long = Pictures of the sequence have lost their start: they are neither read nor judged, and parameters may have been lost with them.
sheet-why-capture-start = first picture cut by the start of the capture
sheet-why-capture-start-long = The capture starts in the middle of the first picture, which is not judged. This is normal, and does not affect the verdict.
sheet-why-before-pmt = start of the video before the PMT
sheet-why-before-pmt-long = The video starts before the table (PMT) that declares it, and what comes before this table was not read: a picture cut by it is not judged, and parameters placed before it may be missing.
sheet-why-near-pmt = first picture started before the PMT
sheet-why-near-pmt-long = The start of the first picture is before the table (PMT) that declares the video: it is not judged. This table arrives less than 0.5 s after the start of the capture: this is normal, and does not affect the verdict.
sheet-why-before-access = pictures before the first access point
sheet-why-before-access-long = Pictures before the first access point refer to parameters (SPS, PPS) that were not received: they are not judged. This is normal for a capture taken while on air, and does not affect the verdict.
sheet-why-segment-unreachable = unreachable segment
sheet-why-segment-unreachable-long = A segment could not be read.
sheet-why-encrypted = encrypted video
sheet-why-encrypted-long = The video is encrypted: its content cannot be checked.
sheet-why-profile-unjudged = profile not covered
sheet-why-profile-unjudged-long = The rules do not know this profile; a report message says so.
sheet-why-disabled = { $rules } turned off
sheet-why-disabled-long = The { $rules } are turned off in the settings.
sheet-why-other = reason not given
sheet-why-other-long = The check did not judge this value, for a reason this version does not name.
sheet-rules-order = unit order rules
sheet-rules-profile = profile rules
sheet-rules-level = level rules
sheet-rules-output = picture output rules
sheet-rules-systems = Systems rules (AUD and descriptor)
sheet-rules-dvb = DVB rules
sheet-rules-hdr = HDR rules

## Syntax tab: sheet, raw view and links (M8e, UI.SHEET.01, UI.SHEET.02, UI.CONF.STATUS.01)
syntax-raw = Raw view
syntax-raw-tip = Show or hide, on the right, the syntax tree of the current access unit (AUD, VPS, SPS, PPS, SEI, slices)
syntax-params-fold-tip = Collapse the active parameter sets
syntax-params-unfold-tip = Expand the active parameter sets
syntax-message-tip = Go to the message of this element in the report
syntax-message-gone = This message is no longer in the report: the check has been launched again or replaced since.
syntax-message-none = The report has no message for this element at this picture: it is reported at another picture, or counted as muted.
syntax-message-unchecked = No message in the report yet for this element.
syntax-field-missing = Field “{ $field }” not found in the raw view of picture { $frame }: its unit is missing there or not detailed.
hex-pick-raw = Open the raw view and select an element to show its bytes.
status-conformance = Video compliance: { $state }
status-conformance-off = not checked
status-conformance-waiting = check pending
status-conformance-running = check running
status-conformance-cancelled = check stopped
status-conformance-failed = check failed
status-conformance-unread = state unreadable
status-conformance-no-params = unreadable parameters
status-conformance-no-params-tip = No readable parameter set in this video.
status-conformance-tip = Compliance messages of the report for the selected video (standards only).
status-conformance-launch = To get it: “Launch the check”, at the top of the sheet.
status-conformance-relaunch = To get it: “Launch the check again”, at the top of the sheet.
status-conformance-open = Click: open the sheet
report-check = Video compliance
report-empty-unchecked-body = The video has not been checked in full: the reason is above.
data-open-sheet = Sheet ›
data-open-sheet-tip = Open the plain-language sheet at row “{ $row }”, with its verdict
analysis-banner-remote = Remote content: these analyses have to read the whole media again, which may download it.
analysis-banner-conformance-off = Video check: its automatic launch is turned off (settings).
analysis-banner-no-rule = Video check: every compliance rule is turned off (settings), only the syntax would be checked.
analysis-status-impossible = Analyses not launched: the indexing stopped before the end. Open the content again to index it in full.
sheet-col-label-tip = Parameter of the video, in plain language
sheet-col-value-tip = Value read from the stream, in plain language
sheet-col-raw-tip = Fields of the stream and their coded value
sheet-col-verdict-tip = Verdict of the compliance check for this row
sheet-col-actions-tip = Message of the report, field of the raw view
sheet-rules-all = compliance rules
sheet-why-disabled-then = The { $rules } were turned off for this check; the settings have changed since.
sheet-wait-settings-changed = Check not launched: the settings have changed since the content was opened, when they did not launch it.
sheet-nothing-yet = no fault so far
sheet-not-judged = sequence not judged
sheet-rows-unjudged = { $n } not judged
sheet-empty-running = The check of the video may tell the cause in the report.
sheet-empty-no-cause = The check is finished, and the report has no message about these parameters.
sheet-note-beyond = The current picture is beyond the listed sequences, which are too many: the sheet shows the last listed sequence, not the one of the picture.
analysis-banner-settings-changed = Video check: the settings have changed since the content was opened, when they did not launch it.
status-conformance-running-percent = check running, { $percent }%
status-conformance-running-tip = Check of the video running: the counts can still go up.
status-conformance-syntax = syntax fault
status-conformance-syntax-tip = A row of the sheet is at fault by a message of the Syntax family of the report, which the counts leave out.
status-conformance-unread-tip = The parameters of the sequence of the current picture could not be read: nothing is judged there.

## Report subfamilies and compliance settings (M8e, UI.CONF.REPORT.01, UI.CONF.SET.01)
report-sub-video-order = Unit order
report-sub-video-order-tip = Presence and order of NAL units (H.264, HEVC) or headers (MPEG-2) in each access unit
report-sub-video-profile = Profile
report-sub-video-profile-tip = Coding tools allowed by the declared profile
report-sub-video-level = Level
report-sub-video-level-tip = Size, frame rate, bitrate and buffers within the limits of the level and tier
report-sub-video-output = Output order
report-sub-video-output-tip = Picture reordering, compared with what the stream declares
report-sub-video-systems = Systems
report-sub-video-systems-full = Systems (AUD and descriptor)
report-sub-video-systems-tip = Video carriage in TS (ISO/IEC 13818-1): access unit delimiters and video descriptor of the PMT. No effect outside a TS
report-sub-video-dvb = DVB
report-sub-video-dvb-tip = ETSI TS 101 154 rules: format, colour, random access. To be turned on in the settings, no effect outside a TS
report-sub-video-hdr = HDR
report-sub-video-hdr-tip = Consistency of the PQ or HLG transfer with the primaries and the HDR metadata
report-sub-video-pass = Check
report-sub-video-other = Other
report-sub-video-other-tip = Messages of the indexing, of the reading of an MP4 and of the course of the check
report-sub-video-timing = Timing
report-sub-video-timing-tip = Timestamp drift: margin before decoding, cadence, audio/video offset
report-sub-video-buffer = Buffer
report-sub-video-buffer-tip = Decoder buffer overflow or underflow (T-STD, CPB, DPB, VBV)
report-see-timing = Show in Timing
report-see-timing-tip = Opens the Timing tab centred on this defect
report-subfamily-video-tip = Choose the subfamilies shown; the counts and the export follow
report-subfamily-none = None
report-subfamily-all-tip = Check all or uncheck all
report-empty-no-subfamily = No subfamily checked
report-empty-no-subfamily-body = Check at least one box in “Subfamily” to see its messages.
set-sec-conformance = Video compliance
set-sec-conformance-desc = Check of H.264, HEVC and MPEG-2 videos against their standards. The verdicts of the sheet and the messages of the report come from these rules.
set-conf-grp-check = Check
set-conf-auto = Check compliance after indexing
set-conf-auto-tip = Reads the whole video, in the background; can be stopped. Remote content or “On demand” analyses always wait for a request
set-conf-grp-rules = Report subfamilies (Video)
set-conf-dvb = DVB (ETSI TS 101 154)
set-conf-dvb-note = DVB is off by default: turn it on for a DVB broadcast. No effect outside a Transport Stream (MP4, fMP4, elementary stream).
set-conf-note = Applies to the next check; “Launch the check again”, in the sheet, redoes it at once.
set-sec-timing = Timing and buffers
set-sec-timing-desc = Timestamp drift and decoder buffer simulation (T-STD, CPB, DPB, VBV), shown in the Timing tab. With no model declared in the stream, the buffer is estimated and never raises an error.
set-timing-grp-drift = Drift
set-timing-threshold = Drift threshold
set-timing-threshold-tip = Margin before decoding, cadence gap or audio/video gap from which a “Timing” defect is reported, from 0 to { $max } ms
set-timing-threshold-note = At 0, three rules are off: low margin, cadence gap and audio/video gap. A picture that arrives after its decoding is still reported.
set-timing-grp-pass = Buffer check
set-timing-launch = Run the check
set-timing-launch-tip = Reads the whole stream, in the background and cancellable; what is computed stays displayed
set-timing-on-open = When the tab opens
set-timing-after-index = After indexing
set-timing-timing-tip = Margin before decoding, cadence steps, audio/video offset
set-timing-buffer-tip = Decoder buffer overflow or underflow
set-timing-buffer-note = An estimated buffer (MP4 without HRD) gives information messages, never errors.
set-timing-note = The threshold applies at once to the curves and to the timing messages, without reading the file again. For buffers already checked, use “Check again” in the Timing tab.
sheet-pass-stale-on = Settings changed since this check: { $on }, turned on since, have not been judged.
sheet-pass-stale-off = Settings changed since this check: { $off }, turned off since, still count in the verdicts and the report.
sheet-pass-stale-both = Settings changed since this check: { $on }, turned on since, have not been judged; { $off }, turned off since, still count in the verdicts and the report.
sheet-empty-cause-beyond = The check is finished. The cause was not found among the first { $count } messages of the report about parameters; it may be in the following ones.
sheet-empty-cause-muted = The check is finished. No listed message gives the cause; it may be among the muted messages, counted without being listed.
analysis-banner-settings-changed-all = The settings have changed since the content was opened, when they did not launch these analyses.
shortcuts-sheet-field = Row of the sheet: go to the field
shortcuts-sheet-message = Row of the sheet or element at fault: go to the message
set-conf-dvb-tip = ETSI TS 101 154 rules: format, colour, random access. No effect outside a TS
sheet-running-stale-on = Settings changed since it started: { $on }, turned on since, are not judged by it.
sheet-running-stale-off = Settings changed since it started: { $off }, turned off since, still count in the verdicts and the report.
sheet-running-stale-both = Settings changed since it started: { $on }, turned on since, are not judged by it; { $off }, turned off since, still count in the verdicts and the report.
tree-check-reading = check done, result being read
tree-check-other = check done, result given when the video is selected
sheet-gaps = { $n ->
    [one] { $n } rule not judged
   *[other] { $n } rules not judged
} ({ $why })
sheet-gaps-some = video not judged in full ({ $why })
sheet-capture-start = 1 picture not judged, no effect on the verdict: first picture, cut by the start of the capture
sheet-near-pmt = 1 picture not judged, no effect on the verdict: first picture, started just before the table (PMT) that declares the video
sheet-before-access = Pictures not judged, no effect on the verdict: before the first access point, their parameters were not received
sheet-raw-container = declared by the container
sheet-reopen = Open the file again
sheet-reopen-tip = Opens the file again and indexes it: its analyses start over
sheet-note-before = Picture received before the first parameters: sheet of the sequence that follows.
report-check-others = { $done ->
    [one] { $done } video of { $total } checked.
   *[other] { $done } videos of { $total } checked.
}
report-check-others-cancelled = { $done ->
    [one] Check interrupted: { $done } video of { $total } checked.
   *[other] Check interrupted: { $done } videos of { $total } checked.
}
report-empty-gaps = Not everything was judged: { $gaps }.
report-timing-off = Timing and buffers not analyzed yet: the Timing tab can launch their analysis.
report-timing-index = Timing and buffers not analyzed: indexing stopped before the end. Open the content again to index it fully.
report-timing-stale = Timing and buffers not judged: the file was rewritten since it was opened, open it again to analyze it.
report-timing-running = Timing analysis running: its defects will appear here.
report-timing-cancelled = Timing analysis stopped at { $percent }%: the Timing tab can launch it again.
report-timing-failed = Timing analysis failed at { $percent }%: the Timing tab gives the reason and can launch it again.
report-timing-gaps = Timing and buffers: { $gaps }.
report-timing-unjudged = Timing and buffers: nothing could be judged.
report-buffers-off = Buffers not checked yet: the Timing tab can check them.
report-buffers-index = Buffers not checked: indexing stopped before the end. Open the content again to index it fully.
report-buffers-waiting = Buffer check waiting: it starts by itself, after the running analyses.
report-buffers-decode-mode = Buffer check waiting for the first decoded picture: it tells whether the transport analysis starts by itself, and that one goes first.
report-buffers-running = Buffer check running: its defects will appear here.
report-buffers-cancelled = Buffer check stopped at { $percent }%: the Timing tab can launch it again.
report-buffers-failed = Buffer check failed at { $percent }%: the Timing tab gives the reason and can launch it again.
report-buffers-rules = The rules changed in the settings since the buffer check: the Timing tab can launch it again.
report-empty-timing-one = Only the chosen video counts here: each video has its verdict in the Timing tab.
report-timing-unplaced = This message has no place on the graph: it names neither a picture nor a listed defect. The Timing tab is open on its video.

## Timing tab (M8f, TimingView.dc.html)

tab-timing = Timing
tab-timing-tip = Margin before decoding, picture regularity and audio/video offset over time
shortcuts-group-timing = Timing tab
timing-tools = Timing tab tools
timing-video = Video
timing-video-tip = Video whose timing is shown
timing-audio = Audio
timing-audio-tip = Audio track compared with the video
timing-audio-none = none
timing-zoom = Time zoom
timing-zoom-all = whole file
timing-zoom-all-label = Show the whole file
timing-zoom-all-tip = Time window shown by every graph. A click shows the whole file again.
timing-zoom-span = From { $from } to { $to }.
timing-zoom-in = Zoom in on time
timing-zoom-in-tip = Shows less time, keeping the current picture. Also with the wheel on a graph.
timing-zoom-out = Zoom out on time
timing-zoom-out-tip = Shows more time. Also with the wheel on a graph.
timing-nav = Timing defects
timing-prev = Previous defect
timing-prev-tip = Selects the previous defect and shows it on the graphs
timing-next = Next defect
timing-next-tip = Selects the next defect and shows it on the graphs
timing-position = defect { $at } / { $count }
timing-position-none = { $n ->
    [one] { $count } defect
   *[other] { $count } defects
}
timing-status = Values at the current picture
timing-status-tip = Time and values of the current picture. The cadence offset and A/V are those of the short slice of time that holds it; zooming in refines them.
timing-read-about = Approximate time (≈): the exact time is not known, because the analysis is not finished or the timestamps of the picture do not give it.
timing-read-broken = A break falls in the slice of time of this picture: its values mix both sides, so the cadence offset and A/V are not given.
timing-read-none = current picture not located
timing-read-picture = picture { $n } (display), { $d } (decoding)
timing-read-picture-short = picture { $n } (disp.), { $d } (dec.)
timing-read-margin = margin { $v } ms
timing-read-no-margin = margin unknown
timing-read-why = Margin unknown: { $why }.
timing-read-unsure = Margin given but not judged: { $why }.
timing-read-cadence = cadence offset { $v } ms
timing-read-av = A/V { $v } ms
timing-read-range = { $min } to { $max }
timing-ms = { $v } ms
timing-s = { $v } s
timing-drift = Drift
timing-drift-tip = Margin before decoding, offset from the cadence and audio/video offset, in milliseconds. A flat curve is regular.
timing-buffer = Buffer
timing-buffer-tip = Memories where the decoder keeps data before decoding it. Too empty, the picture arrives too late; too full, data is lost.
timing-defects = Defects
timing-defects-count = Defects ({ $count })
timing-defects-tip = Timing defects found, each with its start, duration and worst value.
timing-fold-tip = A click folds or unfolds this panel.
timing-max = Maximize the { $panel } panel
timing-max-tip = Gives this panel the full height; the others keep their header
timing-restore-tip = Gives the other panels their space back
timing-margin = margin before decoding
timing-margin-tip = Time between the full arrival of a picture and the instant set to decode it (DTS). Below zero, the picture arrives too late, except within 0.012 ms: this is the accuracy allowed for timestamps.
timing-cadence = cadence offset
timing-cadence-to = offset from { $rate } pictures/s
timing-cadence-tip = Offset between the display time (PTS) of a picture and the one it would have at a steady cadence. Above zero, the picture is displayed too late; below, too early.
timing-cadence-declared = Reference: { $rate } pictures/s, declared by the stream.
timing-cadence-recognised = Reference: { $rate } pictures/s, usual cadence recognised from the PTS, missing pictures left out.
timing-cadence-measured = Reference: { $rate } pictures/s, measured on the stream itself, missing pictures left out: it cannot show a slow drift.
timing-cadence-varies = The cadence changes during the file; this is the one of its longest part without a break.
timing-av = audio/video offset
timing-av-tip = Lead gained or lost by the video over the audio since the start, from the duration of what was received. An offset is not proof that sound and picture are out of sync: a missing picture or a wrongly declared cadence creates one too, even when the PTS are right.
timing-na-margin = No margin before decoding: { $why }.
timing-na-cadence = No cadence offset: { $why }.
timing-na-av = No audio/video offset: { $why }.
timing-why-no-arrival = this format has no arrival time (it comes from the PCR of a transport stream)
timing-why-no-timestamps = the pictures have no timestamps
timing-why-too-few-pictures = too few pictures to measure
timing-why-variable-rate = variable cadence, picture missing earlier in the sequence or strong jitter
timing-why-no-audio = no audio track to compare
timing-why-unknown-level = the level of the stream is unknown
timing-why-unknown-rate = the cadence is neither declared nor recognised
timing-why-encrypted = the content is encrypted
timing-why-loss = packets may be lost, or a splice is not announced
timing-why-not-copied = a part is not in the local copy
timing-why-damaged = bytes of the picture are lost
timing-why-before-access = before the first access point, as at the start of any capture
timing-why-access-late = no access point in the first 10 seconds
timing-why-before-pcr = before the first clock value (PCR), the arrival time is unknown
timing-why-after-last-pcr = after the last clock value (PCR), the arrival time is estimated
timing-why-pcr-absent = the clock (PCR) is missing for more than one second
timing-why-clock-break = the clock jumps at this point
timing-why-too-many-segments = the clock is cut too often to date the pictures
timing-why-no-stamp = some pictures have no timestamp of their own
timing-why-unknown-duration = the display duration of an earlier picture is unknown
timing-why-unknown-byte = the exact end of the picture in its packet is not known
timing-why-second-field = the decoding time of the second field is not written in the stream
timing-why-picture-24h = the stream announces 24-hour pictures, which may go without a timestamp
timing-why-low-delay = the stream declares low delay, which allows a picture to arrive after its decoding time
timing-why-trick-mode = the stream is in trick mode (slow motion, fast forward), which allows a picture to arrive after its decoding time
timing-why-backlog = too much data was waiting in the simulation, which restarted from an empty buffer
timing-why-no-schedule = the stream announces delays (HRD or vbv_delay), but they are missing or unreadable
timing-why-before-buffering = before the first buffering_period SEI, which sets the HRD times, as at the start of any capture
timing-why-buffering-late = the first buffering_period SEI, which sets the HRD times, comes more than 10 s after the start, or at an unknown time
timing-why-hrd-delay = the HRD removal delay (cpb_removal_delay) does not advance or starts again from 0, or the HRD values are out of all proportion
timing-why-decoding-unit = the HRD is declared per decoding unit, and only the one per picture is simulated
timing-why-unknown-size = the exact size of the pictures is unknown in this container, and the result depends on it
timing-why-stream-edge = the picture before the first one, or after the last one, is unknown
timing-why-sequence-edge = a sequence starts or ends in the middle of the stream, or the check restarts after a loss
timing-why-unreadable = picture headers, or the parameters they refer to, are missing or unreadable
timing-why-unknown-refs = pictures depend on references from before the start or before a loss
timing-why-mixed-delays = vbv_delay gives a delay for some pictures and none (0xFFFF) for others
timing-why-removal-late = in low delay, a picture leaves the VBV later than planned, and the times after it are no longer certain
timing-why-level-limit = the bit rate or buffer limit of the declared level cannot be used
timing-why-nothing-declared = the declared bit rate or buffer size is zero
timing-why-rate-too-high = the declared bit rate is more than ten times that of the level, so it is probably wrong
timing-why-buffer-too-large = the declared buffer is larger than the maximum of the level, and the standard no longer defines the model
timing-why-unknown-schedule = the descriptor points to a CPB (target_schedule_idx) that the stream does not declare
timing-why-several-cpbs = the stream declares several CPBs, and nothing says which one the transport follows
timing-why-no-clock = the HRD is declared without its clock (num_units_in_tick and time_scale)
timing-why-extreme = the HRD values are out of all proportion, and cannot be computed exactly
timing-why-dpb-too-large = the declared DPB is larger than 16 pictures, the maximum of the standard
timing-why-no-rate = neither timestamps nor a declared frame rate, so the pictures have no time
timing-why-unknown-profile = the analysis does not know the bit rate and buffer limits of this profile
timing-why-mpeg1 = the video is MPEG-1, whose buffer is not simulated
timing-why-maybe-still = a picture may be a still picture, allowed 60 s in the buffers, but the PMT does not say so
timing-why-no-hrd = the stream declares no HRD, which is not an error
timing-why-no-sei = the stream declares a HRD, but not the SEI that give its times
timing-why-unknown-fill = the stream does not say how much data the VBV holds (vbv_delay = 0xFFFF), and this is only known once it is certainly full
timing-why-start-lost = the start of the picture is lost: it is not judged, and is not used to judge the others
timing-why-capture-start = first picture, cut by the start of the capture: nothing is missing from the stream
timing-why-before-pmt = the start of the picture is before the table (PMT) that declares the video, and was not read: the picture is not judged, and is not used to judge the others
timing-why-near-pmt = the start of the picture is before the table (PMT) that declares the video, received less than 0.5 s after the start of the capture: this is normal, and nothing is missing from the stream
timing-why-other = reason this version cannot name
timing-break-tip = { $cause }, at { $at }. The curves stop and start again: nothing joins them.
timing-cut = No curve at this zoom: every point holds a break, and drawing it would join two unrelated parts.
timing-cut-zoom = Zoom in
timing-breaks-more = { $n ->
    [one] Only the first { $shown } breaks of this window have a mark; { $count } more is drawn without an explanation. Zoom in to see it.
   *[other] Only the first { $shown } breaks of this window have a mark; { $count } more are drawn without an explanation. Zoom in to see them.
}
timing-break-pcr-discontinuity = Clock (PCR) discontinuity announced by the stream
timing-break-pcr-pid = The PID that carries the clock (PCR) changed
timing-break-pcr-anomaly = Unannounced clock (PCR) jump
timing-break-pts-discontinuity = Timestamp (PTS) jump
timing-break-loss = Lost packets, or an unannounced splice
timing-break-period = New manifest period
timing-break-init = New initialization segment
timing-break-other = Break in the time axis
timing-threshold = threshold { $ms } ms
timing-threshold-tip = Margin below which the analyzer warns. It is a setting: no standard sets this value.
timing-drift-alt = Graph over time: { $curves }. The values at the current picture are in the toolbar.
timing-stats = { $curve } { $min } to { $max } ms
timing-stats-tip = Figures of the time window shown, to within 100 ms: the smallest or the largest may come from a picture just outside, even across a break. The slope is how much the offset changes per hour.
timing-stats-none = no value in this window
timing-reading = reading…
timing-slope = slope { $v } ms/h
timing-slope-running = slope not computed: analysis running
timing-slope-stopped = slope not computed: analysis not finished
timing-slope-unjudged = slope not computed: no picture could be judged
timing-slope-measured = slope not computed: cadence measured on the stream
timing-slope-short = slope not computed: less than 10 s without a break
timing-slope-none = slope not computed
timing-step = largest step { $v } ms
timing-partial = incomplete values
timing-partial-why = incomplete values: { $why }
timing-pictures = { $n ->
    [one] { $count } picture
   *[other] { $count } pictures
}
timing-worst = worst { $v } ms
timing-worst-bytes = worst { $v } bytes
timing-worst-bits = worst { $v } bits
timing-ep-margin-low = Margin before decoding below the { $threshold } ms threshold
timing-ep-pts-before-dts = Display set before decoding (PTS before DTS)
timing-ep-dts-not-increasing = Decoding times (DTS) that do not move forward
timing-ep-dts-without-pts = DTS written without PTS
timing-ep-dts-redundant = DTS written although equal to the PTS
timing-ep-pts-missing = PTS missing where it is expected
timing-ep-cadence-drift = Gradual offset from the cadence
timing-ep-cadence-step = PTS step
timing-ep-av-drift = Changing audio/video offset
timing-ep-late = Picture arrived after its decoding time (DTS)
timing-ep-tb-overflow = Transport buffer (TB) overflow
timing-ep-mb-overflow = Multiplexing buffer (MB) overflow
timing-ep-eb-overflow = Video buffer (EB) overflow
timing-ep-eb-underflow = Picture incomplete in the video buffer (EB) when decoded
timing-ep-mb-underflow = Data missing from the multiplexing buffer (MB)
timing-ep-tb-not-empty = Transport buffer (TB) never empty for more than one second
timing-ep-mb-not-empty = Multiplexing buffer (MB) never empty for more than one second
timing-ep-delay = Too much time spent in the buffers
timing-ep-au-too-large = Picture larger than the video buffer (EB)
timing-ep-cpb-overflow = Declared CPB overflow
timing-ep-cpb-underflow = Declared CPB underflow
timing-ep-cpb-initial-delay = Inconsistent CPB initial delay
timing-ep-cpb-initial-range = CPB initial delay out of range
timing-ep-cpb-initial-alt-range = Alternative CPB initial delay out of range
timing-ep-hrd-dts = DTS disagrees with the HRD
timing-ep-hrd-pts = PTS disagrees with the HRD
timing-ep-hrd-output = Uneven output according to the HRD
timing-ep-estimated-underflow = Estimated buffer empty too early
timing-ep-dpb-overflow = Too many pictures to keep in the DPB
timing-ep-vbv-overflow = VBV overflow
timing-ep-vbv-underflow = VBV underflow
timing-ep-vbv-rate = VBV input rate too high
timing-ep-other = Defect { $id }
timing-defect-tip = { $start } · { $meta }. A click selects this defect and opens its possible fix.
timing-graph = Show on the graph
timing-graph-tip = Zooms every graph on this defect
timing-picture = Go to the picture
timing-picture-tip = Goes to the worst picture of the defect, { $n } (decoding order, from 0)
timing-message = Show the message
timing-message-tip = Shows the message of this defect in the report
timing-message-muted-tip = Beyond the muting threshold: counted, not listed in the report
timing-message-gone = This message is no longer in the report.
timing-hint = Possible fix:
timing-pages = { $from } to { $to } of { $listed }
timing-pages-cut = { $from } to { $to } of the { $listed } defects listed, with the worst of each kind; { $total } in all
timing-group = { $title } ({ $count })
timing-page-prev = Previous page
timing-page-next = Next page
timing-gaps = { $n ->
    [one] { $n } rule not fully judged: { $why }
   *[other] { $n } rules not fully judged: { $why }
}
timing-mainly = { $why } (main reason)
timing-note-edge = { $n ->
    [0] Pictures are not judged, with no effect on the verdict: { $why }.
    [one] { $count } picture not judged, with no effect on the verdict: { $why }.
   *[other] { $count } pictures not judged, with no effect on the verdict: { $why }.
}
timing-note-exempt = { $n ->
    [one] { $count } rule not applicable: { $why }.
   *[other] { $count } rules not applicable: { $why }.
}
timing-pending = Analysis not finished
timing-reread = The tab could not be read again, it may be out of date: { $reason }
timing-rules-off = No check: the timing and buffer rules are turned off in the settings.
timing-rules-timing-off = The timing rules are turned off in the settings.
timing-rules-buffer-off = The buffer rules are turned off in the settings.
timing-threshold-off = The margin is not checked: its threshold is 0 in the settings.
timing-none = No timing defect.
timing-none-but = No defect found, but { $gaps }.
timing-none-judged = No defect found, but nothing could be judged.
timing-none-all = No timing or buffer defect.
timing-none-buffers = No buffer defect.
timing-unmeasured = Timing not measured: { $why }.
timing-estimate-unjudged = CPB only estimated: it is not judged.
timing-first-access = There is no access point before { $s } s: a decoder cannot start earlier. The pictures before it are not judged.
timing-no-access = No picture is an access point: nothing tells where a decoder can start. This is information only, with no effect on the verdict.
timing-no-video = No video
timing-no-video-body = Timing is measured on the pictures of a video, and this content shows none.
timing-stale = The file was rewritten since it was opened: these measurements no longer apply. Open it again to analyze it.
timing-pass-waiting = The timing analysis starts by itself, as soon as indexing and the running analyses make room for it.
timing-pass-running = Timing analysis running: { $percent }%. The curves grow with it.
timing-pass-cancelled = Timing analysis stopped at { $percent }%: the rest of the file is not judged.
timing-pass-failed = Timing analysis failed at { $percent }%.
timing-pass-failed-why = Timing analysis failed at { $percent }%: { $reason }
timing-launch = Launch the analysis
timing-relaunch = Launch the analysis again
timing-launch-tip = Reads the timestamps of the whole file to draw the curves and look for defects
timing-stop-tip = Stops the timing analysis; it can be launched again
timing-wait-remote-media = Timing analysis not launched: remote content, it has to read all the media again, which may download it.
timing-wait-on-demand = Timing analysis not launched: analyses are set to “On demand”.
timing-wait-index-incomplete = Analysis impossible: indexing stopped before the end. Open the content again to index it fully.
timing-wait-other = Timing analysis not launched.
timing-buffers-unchecked = Buffers not checked
timing-buffers-impossible = This content does not allow checking them. So nothing here tells whether they overflow or run empty.
timing-buffers-remote = Their check was not launched: this content is remote, and reading its video again may download all of it.
timing-buffers-behind = Their check waits for another task to finish: { $job }.
timing-buffers-behind-index = Their check starts after indexing.
timing-buffers-decode-mode = Their check waits for the first decoded picture: it tells whether the transport analysis starts by itself, and that one goes first.
timing-buffers-rules = The rules changed in the settings since this check: its defects are those of the old rules.
timing-buffers-stop-tip = Stops the buffer check; it can be launched again
timing-buffers-relaunch = Check again
timing-buffers-off = Their check was not launched: nothing tells yet whether they overflow or run empty.
timing-buffers-waiting = Their check starts as soon as the running analyses make room for it.
timing-buffers-running = Check running: { $percent }%.
timing-buffers-cancelled = Check stopped at { $percent }%.
timing-buffers-failed = Check failed at { $percent }%.
timing-buffers-failed-why = Check failed at { $percent }%: { $reason }
timing-buffers-launch = Check the buffers
timing-buffers-launch-tip = Replays the arrival of the data to find whether the decoder buffers overflow or run empty
timing-buffers-undone = not checked
timing-buffers-undone-running = not computed yet
timing-buffers-rewritten = The file was rewritten since it was opened: what is shown here no longer holds. Open it again to check its buffers.
timing-buffers-cancelled-curves = Check stopped at { $percent }%: the curves end there, and their defects are not searched for.
timing-buffers-none = No buffer could be simulated.
timing-buffers-none-why = No buffer could be simulated: { $list }.
timing-buffers-gaps = Incomplete check: { $gaps }.
timing-buffers-no-band = No buffer ticked.
timing-model = Buffer model
timing-model-tip = One check computes every model: changing it does not read the file again.
timing-model-missing = Models without a curve here: { $list }.
timing-model-faulty = { $name } · at fault
timing-model-faults = { $n ->
    [one] Defects in another model: { $list }.
   *[other] Defects in other models: { $list }.
}
timing-model-cpb = { $hrd ->
    [nal] NAL
   *[vcl] VCL
} CPB · test { $index }
timing-model-cpb-estimated = Estimated CPB
timing-model-sizes = { $name }, estimated fullness
timing-band-sizes = { $name } (estimated)
timing-sizes-estimated = Estimated fullness: this format rewrites how pictures are split, so their original size is only known approximately. A very small defect can come from that.
timing-tstd-tip = Reference decoder of a transport stream (H.222.0): three buffers in a row, TB, MB then EB.
timing-tb-tip = Transport buffer (TB): 512 bytes that receive each packet of the video and drain into MB. It fills and empties all the time, which is normal; it must not overflow.
timing-mb-tip = Multiplexing buffer (MB): it absorbs the irregularity of the multiplex before EB. If it overflows, the video arrives too fast or too bunched up.
timing-eb-tip = Video buffer (EB): coded pictures wait there to be decoded, and each one leaves at once at its DTS. A picture still incomplete at that time arrived too late.
timing-cpb-tip = Coded picture buffer (CPB) of the H.264 and HEVC reference decoder, with the bit rate, size and delays that the stream declares (HRD).
timing-cpb-estimated-tip = Estimated coded picture buffer (CPB): the stream does not give enough to simulate the real one, so the bit rate and size are assumptions. It shows a trend, never an error.
timing-dpb-tip = Decoded picture buffer (DPB): pictures kept as references or waiting to be displayed. It is counted in pictures.
timing-vbv-tip = Buffer of the MPEG-2 reference decoder (VBV): it fills at the declared bit rate, and each picture leaves at once when decoded. When the stream gives no delay (vbv_delay = 0xFFFF), its content is unknown at first: the curve starts once it is known for sure.
timing-size = Maximum size (dashed): { $v }
timing-size-varies = Maximum size (dashed lines): from { $min } to { $max } along the stream, and percentages refer to the largest
timing-size-pending = Maximum size known at the end of the check
timing-unit = Buffer scale
timing-unit-bits = bits
timing-unit-pictures = pictures
timing-unit-tip = Only changes how values are written. With %, 100% is the maximum size of each buffer.
timing-unit-pending-tip = No percentage while the size of the buffer is unknown.
timing-pct = { $n }%
timing-pct-low = < 1%
timing-fill = { $name } { $min } to { $max }
timing-fill-pictures = { $name } { $min } to { $max } { $n ->
    [one] picture
   *[other] pictures
}
timing-fill-tip = Lowest and highest fullness in the time window shown, to within 100 ms.
timing-fill-estimated-tip = Lowest and highest estimated fullness in the time window shown, to within 100 ms.
timing-buffer-alt = Graph of the fullness of { $name } over time. { $size }. The value at the current picture is read in the toolbar.
timing-mark-several = { $count } defects too close to tell apart at this zoom; the worst:
timing-mark-estimated = This is information, from an estimated buffer.
timing-mark-cpbs = It concerns one of the declared CPBs, not necessarily this one: its message tells which.
timing-estimate-title = Estimated.
timing-estimate-level = Assumptions: { $rate } and { $size }, default values of its level; initial delay of { $delay } s.
timing-estimate-named = Assumptions: { $rate } and { $size }, default values of its level ({ $level }); initial delay of { $delay } s.
timing-estimate-declared = Assumptions: { $rate } and { $size }, declared by the stream; initial delay of { $delay } s.
timing-estimate-varies = They change further along the stream.
timing-estimate-pending = The assumptions will be known at the end of the check.
timing-estimate-tip = The stream does not give enough to simulate its real buffer: this one is estimated. A dip is the effect of a bit rate peak; it is information, not an error. This model never overflows.
timing-fine = Pictures decoded in the window
timing-fine-tip = Picture { $n } (decoding order, from 0), type { $kind }, removed at { $at }. A click goes to it.
timing-fine-some = For lack of room, one picture in { $n } has its number.
timing-fine-unread = The picture by picture detail could not be read again from the file: the curves are to within 100 ms.
timing-read-fill = { $name } { $v }
timing-read-fill-tip = The fullness of a buffer is given just before the picture leaves it; at a large scale, it is the range of the small time slice that contains it.
timing-read-fill-estimated = The fullness given is that of an estimated buffer.
