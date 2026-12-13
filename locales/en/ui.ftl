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
