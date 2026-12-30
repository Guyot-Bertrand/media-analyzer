# Messages du moteur (identifiants Fluent) — catalogue en.
# Aucune clé tant qu'aucune crate ne déclare de messages ; chaque crate ajoute ses clés avec
# les mêmes variables dans fr et en (vérifié par check_catalog de ma-testkit).

# TS packet layer (ma-ts)
ts-resync = TS synchronization lost: { $skipped } bytes skipped before packets were found again.
ts-truncated-packet = Incomplete last TS packet: { $bytes } bytes present.
ts-adaptation-length = Invalid adaptation field (length { $length }): packet skipped.

# PSI/SI sections (ma-ts)
ts-psi-incomplete = PSI/SI section dropped before its end ({ $bytes } bytes received).
ts-psi-crc = PSI/SI section ignored: wrong CRC-32 (table_id { $table_id }).
ts-pmt-changed = PMT of program { $program } changed (version { $version }).
ts-psi-too-long = PSI/SI section dropped: section_length { $length } too large.
ts-psi-invalid = Invalid PSI/SI section ignored (table_id { $table_id }).
ts-psi-pointer = PSI/SI section ignored: pointer_field { $pointer } beyond the packet payload ({ $available } bytes after it).
ts-psi-section-missing = Incomplete table (table_id { $table_id }): section { $section } not received (sections 0 to { $last }).

# Continuity and PES (ma-ts)
ts-cc-gap = Continuity counter break on PID { $pid }: expected { $expected }, got { $got }.
ts-scrambled = PID { $pid } is scrambled: its payload is ignored.
ts-pes-invalid = Invalid or incomplete PES header on PID { $pid }: PES ignored.

# Video index (ma-ts)
ts-au-no-pts = Picture without PTS on PID { $pid }: PTS estimated.
ts-au-too-large = Picture ignored on PID { $pid }: { $size } bytes, more than the maximum picture size.
ts-au-unresolved = Picture ignored on PID { $pid }: position or PES not found in the stream.
ts-capture-starts-mid-picture = The video on PID { $pid } starts in the middle of a picture: { $why ->
        [before_pmt] the start of this picture is before the table (PMT) that declares the video
        [pes_start] lost or unreadable packets come before it, and the start of this picture may have been among them
       *[capture_start] the start of this picture is before the start of the file
    }. What is left of it: { $bytes ->
        [one] { $bytes } byte
       *[other] { $bytes } bytes
    } in { $packets ->
        [one] { $packets } packet
       *[other] { $packets } packets
    }.
ts-pictures-before-pmt = { $pictures ->
        [one] { $pictures } PES start received
       *[other] { $pictures } PES starts received
    } on PID { $pid } ({ $packets ->
        [one] { $packets } packet
       *[other] { $packets } packets
    }) before the table (PMT) that declares the video. The index starts after this table.
ts-picture-missing = Packets lost on PID { $pid }: { $count ->
        [one] { $count } picture is missing, placed from its neighbours
       *[other] { $count } pictures are missing, placed from their neighbours
    }.
ts-picture-missing-about = Long loss on PID { $pid }: { $count ->
        [one] about { $count } picture is missing
       *[other] about { $count } pictures are missing
    }, shown as a single entry. The numbers of the following pictures are approximate.
ts-picture-missing-unknown = { $why ->
        [clock_break] Break on PID { $pid }: the counter and the clock change here (loss, or files joined end to end), unknown number of missing pictures
        [variable_rate] Loss on PID { $pid }, unknown number of missing pictures: the rate of the neighbouring pictures is not regular, or not established
        [unequal_durations] Loss on PID { $pid }, unknown number of missing pictures: pictures do not all have the same duration, several numbers are possible
       *[several_losses] Loss on PID { $pid }, unknown number of missing pictures: several losses follow each other between two timestamped pictures
    }. The numbers of the following pictures are approximate.
ts-picture-start-lost = Start of picture lost on PID { $pid }: { $bytes ->
        [0] no bytes received
        [one] { $bytes } byte received
       *[other] { $bytes } bytes received
    }, { $packets ->
        [0] unknown number of packets lost
        [one] at least { $packets } packet lost
       *[other] at least { $packets } packets lost
    }.
ts-pts-discontinuity = PTS discontinuity on PID { $pid }: new presentation segment.
ts-index-forced-publish = Too many pictures pending on PID { $pid }: { $count } pictures published without waiting for an access point.
syn-events-lost = Incomplete syntax report: { $count } events (faults or parameter sets) lost, framer queue full.

# Tracks other than video (ma-ts)
ts-audio-resync = Audio track on PID { $pid }: { $skipped } bytes outside any frame skipped (resynchronization).
ts-events-capped = More than { $max } events (ID3, SCTE-35) in the file: the following ones are not recorded.

# Work space (ma-store)
store-workdir-remote = The work directory { $dir } is on a network file system: falling back to { $fallback }.
store-workdir-unsafe = Work directory refused: { $dir } is not safe (reason: { $reason }).
store-workdir-fallback-remote = The work directory is on a network file system, and so is the fallback directory { $dir }: no local directory to hold the working database.
store-workspace-full = The workspace has reached its maximum size ({ $max } MiB, setting “Maximum workspace size”): indexing stops, partial results are kept.
store-cache-full = The workspace has reached its maximum size ({ $max } MiB, setting “Maximum workspace size”): a segment is read without being kept in cache, indexing continues.
store-workspace-low-disk = The disk of the work directory { $dir } has only { $free } MiB free, less than the maximum workspace size ({ $max } MiB).
store-workspace-busy = The workspace cannot be emptied while content is open.

# Opening a file (ma-open)
open-empty = The file is empty: nothing to analyze.
open-access-denied = Access denied: the file cannot be read (insufficient permissions).
open-not-found = File not found: it may have been moved or deleted.
open-not-copied = Not in the local copy: this variant, rendition or Representation has no file in the copy (not selected, impossible to copy, copy failed, or files removed since). To analyze it, open the original manifest or make the copy again.
open-copy-table = Local copy refused: its table "correspondance.txt" { $fault ->
    [version] comes from another version of media-analyzer
    [too_large] exceeds the allowed size
    [name] contains, line { $line }, a file name the application cannot have written
    [duplicate] names the same file twice, line { $line }
    [fingerprint] does not match the original manifests; one of them is missing or was modified
    [link] is a symbolic link, or leads to a link
    [denied] cannot be read: access denied
    [disk] cannot be read: disk error
   *[line] is unreadable, line { $line }
}. No file of the copy is read. Make the copy again.
open-unrecognized = Unrecognized or unsupported format.
open-no-video = No video stream in this file.
open-io = The file could not be read (read error, file truncated or modified while reading).
open-workspace = The work database could not be created in the work directory.
open-abandoned = Opening abandoned: the file was closed.
open-analysis-settings = Analysis settings refused: a duration is zero or the mean bitrate window exceeds 10 minutes.

# Raw elementary stream index (ma-open)
es-recovery-unresolved = Recovery point without a recovery picture found: recovery interval limited to { $frames } pictures.
ott-too-many-segments = The playlist or Representation has { $count } segments, beyond the limit of { $max } segments.
ott-plan-overflow = The manifest describes out-of-range byte ranges: the variant or Representation is not opened.
ott-segment-lost = Segment { $number } missing: { $error ->
        [status] the server answered with HTTP status { $status }
        [timeout] timed out
        [certificate] certificate refused
        [protocol] invalid or incomplete response
        [too-large] segment too large
        [cancelled] read cancelled
        [refused] address refused (a remote manifest does not designate local files)
        [not-copied] not in the local copy (nothing is requested from the server)
        [not-copied-pending] not received yet: the local copy was interrupted
        [not-copied-not-media] not in the local copy: the server gave a manifest instead of media
        [not-copied-unreadable] not in the local copy: the playlist received is unreadable
        [not-copied-place] not in the local copy: its file could not be written
        [not-copied-uncopiable] not in the local copy: its Representation cannot be copied
        [copy-altered] the file of the local copy is missing, unreadable or has changed
       *[unreachable] server unreachable
    }. Indexing resumes at the next segment, marked discontinuous.
ott-encrypted-not-indexed = Encrypted variant ({ $method }): the segment table is read, but the content is not indexed (no byte is ever decrypted).
ott-encrypted-no-decode = Encrypted variant ({ $method }): the transport stream is indexed, but pictures are neither decoded nor checked (their data is encrypted).
ott-audio-rendition-m9 = Separate audio rendition “{ $name }”: only the segment table and events are read; audio analysis will come in a later version.
ott-manifest-budget = Manifest too large: { $skipped } media playlists are not read (at most { $max } playlists, 64 MiB of text and 1,000,000 segments per manifest).
ott-local-copy = Local copy of "{ $url }".
ott-local-copy-live = Local copy of live content ("{ $url }"): snapshot of the segments listed at download time; the rest of the live stream is not copied.
ott-local-copy-partial = Local copy interrupted before the end: what was not received is neither analyzed nor checked. Start the same copy again to complete it.
hls-reconstructed = Unlisted segments reconstructed: { $before } before the playlist window and { $after } after, found { $mode ->
        [listing] by listing the directory
       *[probe] by probing the server
    }.
hls-reconstruct-no-pattern = No naming pattern common to the listed segments (timestamped or hashed names, numbers that do not follow the sequence): unlisted segments are not reconstructed.
hls-reconstruct-byterange = EXT-X-BYTERANGE variant (a single file): unlisted segments cannot be reconstructed.
hls-reconstruct-key-unknown = The listed segments do not all share the same key: the key of the reconstructed segments is unknown.
hls-duration-mismatch = Total duration of { $duration } s, differing from that of base variant { $base } ({ $base_duration } s) by more than one target duration ({ $target } s).
hls-segment-count-mismatch = { $count } segments, against { $base_count } for base variant { $base }, for the same total duration.
hls-playlist-unreachable = Media playlist unreachable: { $error ->
        [status] the server answered with HTTP status { $status }
        [timeout] timed out
        [certificate] certificate refused
        [protocol] invalid response, or not an HLS media playlist
        [too-large] playlist too large
        [cancelled] read cancelled
        [refused] address refused (a remote manifest does not designate local files)
        [not-copied] not in the local copy (nothing is requested from the server)
        [not-copied-pending] not received yet: the local copy was interrupted
        [not-copied-not-media] not in the local copy: the server gave a manifest instead of media
        [not-copied-unreadable] not in the local copy: the playlist received is unreadable
        [not-copied-place] not in the local copy: its file could not be written
        [not-copied-uncopiable] not in the local copy: its Representation cannot be copied
        [copy-altered] the file of the local copy is missing, unreadable or has changed
       *[unreachable] server unreachable
    }.
hls-playlist-not-copied = Not copied: this media playlist is not in the local copy{ $reason ->
        [not-copied-not-media] {""}, as the server gave something else
        [not-copied-unreadable] {""}, as the one received is unreadable
        [not-copied-place] {""}, as its file could not be written
        [not-copied-pending] {""}, interrupted before receiving it
       *[not-copied] {""}
    }. It is neither read from the server nor checked.
hls-segment-unreachable = Segment { $number } unreachable: { $error ->
        [status] the server answered with HTTP status { $status }
        [timeout] timed out
        [certificate] certificate refused
        [protocol] invalid or incomplete response
        [too-large] segment too large
        [cancelled] probe cancelled
        [refused] address refused (a remote manifest does not designate local files)
        [not-copied] not in the local copy (nothing is requested from the server)
        [not-copied-pending] not received yet: the local copy was interrupted
        [not-copied-not-media] not in the local copy: the server gave a manifest instead of media
        [not-copied-unreadable] not in the local copy: the playlist received is unreadable
        [not-copied-place] not in the local copy: its file could not be written
        [not-copied-uncopiable] not in the local copy: its Representation cannot be copied
        [copy-altered] the file of the local copy is missing, unreadable or has changed
       *[unreachable] server unreachable
    }.
hls-init-unreachable = Initialization section (EXT-X-MAP) unreachable: { $error ->
        [status] the server answered with HTTP status { $status }
        [timeout] timed out
        [certificate] certificate refused
        [protocol] invalid or incomplete response
        [too-large] resource too large
        [cancelled] probe cancelled
        [refused] address refused (a remote manifest does not designate local files)
        [not-copied] not in the local copy (nothing is requested from the server)
        [not-copied-pending] not received yet: the local copy was interrupted
        [not-copied-not-media] not in the local copy: the server gave a manifest instead of media
        [not-copied-unreadable] not in the local copy: the playlist received is unreadable
        [not-copied-place] not in the local copy: its file could not be written
        [not-copied-uncopiable] not in the local copy: its Representation cannot be copied
        [copy-altered] the file of the local copy is missing, unreadable or has changed
       *[unreachable] server unreachable
    }.
hls-init-unreadable = Initialization section (EXT-X-MAP) unreadable: the server answers, but these bytes are not the header of an MP4 (moov box missing or damaged).
hls-segment-empty = Segment { $number } empty: the server answers, but without a single byte.
hls-media-sequence-shifted = Sequence numbers shifted by { $shift } from base variant { $base }, for the same content: RFC 8216 allows it (§6.2.4, §6.3.2), and segments are compared with this shift.
hls-segment-misaligned = Segment alignment fault: segment { $number } starts { $offset_ms } ms away from that of base variant { $base } (tolerance: { $tolerance_ms } ms).
hls-segment-not-rap = Segment { $number } does not start with a random access point, although EXT-X-INDEPENDENT-SEGMENTS announces it.
hls-codecs-mismatch = Declared CODECS “{ $declared }”, but the head of the first segment shows { $codec }{ $profile ->
    [0] {""}
   *[other] {" "}(profile { $profile }, level { $level })
}.
hls-resolution-mismatch = Declared RESOLUTION { $declared }, but the head of the first segment shows { $measured }.
hls-bandwidth-exceeded = Measured peak bitrate of { $measured } b/s (group of segments starting at segment { $number }), above BANDWIDTH ({ $declared } b/s) by more than 10%.
hls-average-bandwidth-off = Measured average bitrate of { $measured } b/s, more than 10% away from AVERAGE-BANDWIDTH ({ $declared } b/s).
hls-average-bandwidth-unchecked = Bitrate of audio rendition { $rendition } unknown: AVERAGE-BANDWIDTH, which covers video and audio, not checked.
hls-average-bandwidth-partial = AVERAGE-BANDWIDTH not checked: { $count ->
        [one] one segment is
       *[other] { $count } segments are
    } missing from the local copy, and the average bitrate counts them all.
hls-events-capped = More than { $max } event tags in the variant playlist: the following ones are not recorded.
hls-cue-without-scte35 = Break declared on segment { $number } without any SCTE-35 section in this segment or the previous one, although the variant carries an SCTE-35 PID.
hls-scte35-not-declared = SCTE-35 section in segment { $number } without any manifest event tag in this segment or the previous one.

# TR 101 290 checks (ma-tr101290)
tr-sync-loss = Sync loss (1.1): three consecutive bad sync bytes, or resynchronization off the packet grid.
tr-sync-byte = Sync byte error (1.2): { $value } instead of 71 (decimal values; 71 = 0x47).
tr-sync-offgrid = Sync byte error (1.2): { $skipped } stray bytes in place of the expected packet.
tr-sync-regained = Sync regained: five consecutive correct sync bytes.
tr-cc-error = Continuity count error (1.4): expected counter { $expected }, got { $got }.
tr-cc-duplicate = Continuity count error (1.4): counter { $cc } repeated more than once.
tr-transport-error = Transport error (2.1): transport error indicator set.
tr-format-unsupported = { $format }-byte (timestamped) packets: outside the scope of TR 101 290, indicators not evaluable.
tr-pmt-budget = PMT of program { $program } ignored: analysis limit reached (too many streams declared by PMTs, or more than 32 programs declaring the same PID).
tr-pat-interval = PAT error (1.3): no PAT for more than { $limit_ms } ms (since packet { $since_packet }).
tr-pat-table-id = PAT error (1.3): section with table_id { $table_id } on PID 0x0000.
tr-pat-scrambled = PAT error (1.3): PID 0x0000 packet scrambled (scrambling_control { $scrambling }).
tr-pmt-interval = PMT error (1.5): no PMT of program { $program } for more than { $limit_ms } ms (since packet { $since_packet }).
tr-pmt-scrambled = PMT error (1.5): PMT packet of program { $program } scrambled (scrambling_control { $scrambling }).
tr-pid-missing = PID error (1.6): no packet for more than { $limit_ms } ms (since packet { $since_packet }).
tr-crc = CRC error (2.2): { $table } section (table_id { $table_id }) with a wrong CRC.
tr-cat-missing = CAT error (2.6): scrambled packet without a valid CAT.
tr-cat-table-id = CAT error (2.6): section with table_id { $table_id } on PID 0x0001.
tr-no-timebase = No time base (no usable PCR): interval checks cannot be evaluated.
tr-pcr-repetition = PCR repetition error (2.3a): no PCR for more than { $limit_ms } ms (since packet { $since_packet }).
tr-pcr-absent = PCR repetition error (2.3a): no PCR for more than { $limit_ms } ms since the PMT that declares this PCR PID (packet { $since_packet }).
tr-pcr-discontinuity = PCR discontinuity (2.3b): { $delta_ms } ms between two consecutive PCRs, without a discontinuity indicator.
tr-pcr-accuracy = PCR accuracy error (2.4): { $error_ns } ns away from the line of the neighboring PCRs.
tr-pcr-accuracy-vbr = PCR accuracy (2.4) cannot be evaluated: fewer than 90% of this PID's PCRs could be judged (variable local bitrate, or PCRs more than 100 ms apart).
tr-pts-repetition = PTS error (2.5): no PTS for more than { $limit_ms } ms (since packet { $since_packet }, last PTS { $last_pts }).
tr-pts-absent = PTS error (2.5): no PTS for more than { $limit_ms } ms since the PMT that declares the stream (packet { $since_packet }).

# Video syntax: common rules (ma-bits)
syn-unit-truncated = Truncated unit: { $value } bits requested past the end of the data ({ $clause }).
syn-exp-golomb-too-long = Exp-Golomb code with more than 31 leading zeros ({ $clause }): at least { $value } zeros.
syn-unreadable-beyond = Cannot read past this field: its faulty value drives the rest of the syntax ({ $clause }; value { $value }).
syn-trailing-bits = Incorrect RBSP trailing bits ({ $clause }): stop bit is zero, alignment bit is not zero, or extra bytes (value read or bytes left: { $value }).
syn-unit-too-long = Unit of { $value } bytes, reaching the read limit: read up to the limit as cut ({ $clause }).
syn-not-interpretable = Slice cannot be interpreted: parameter set { $value } missing or unreadable ({ $clause }).

# Video syntax: common interpretations (ma-bits)
syn-level = { $major }.{ $minor }
syn-ratio = { $num }:{ $den }
syn-rate = { $num }/{ $den } Hz
syn-reserved = reserved
syn-unspecified = unspecified
syn-dovi-rpu = unspecified by the standard, probably Dolby Vision (RPU metadata)
syn-dovi-el = unspecified by the standard, probably Dolby Vision (enhancement layer)
syn-t35-unknown-provider = unknown provider

# Syntaxe vidéo : valeurs dérivées, avec leur unité (ma-bits)
syn-mbps = { $value } Mb/s
syn-mbps-frac = { $value }.{ NUMBER($frac, minimumIntegerDigits: 3, useGrouping: 0) } Mb/s
syn-mbit = { $value } Mbit
syn-mbit-frac = { $value }.{ NUMBER($frac, minimumIntegerDigits: 3, useGrouping: 0) } Mbit
syn-cpb = { $value } Mbit ({ $seconds }.{ NUMBER($millis, minimumIntegerDigits: 3, useGrouping: 0) } s)
syn-cpb-frac = { $value }.{ NUMBER($frac, minimumIntegerDigits: 3, useGrouping: 0) } Mbit ({ $seconds }.{ NUMBER($millis, minimumIntegerDigits: 3, useGrouping: 0) } s)
syn-ms = { $value } ms
syn-ms-frac = { $value }.{ NUMBER($frac, minimumIntegerDigits: 3, useGrouping: 0) } ms
syn-luminance = { $value } cd/m²
syn-luminance-frac = { $value }.{ NUMBER($frac, minimumIntegerDigits: 4, useGrouping: 0) } cd/m²
syn-chromaticity = { $value }.{ NUMBER($frac, minimumIntegerDigits: 5, useGrouping: 0) }
syn-cropped-size = cropped picture: { NUMBER($width, useGrouping: 0) } × { NUMBER($height, useGrouping: 0) }

# Syntaxe vidéo : champs énumérés (ma-bits)
syn-pic-struct-frame = progressive frame
syn-pic-struct-top = top field
syn-pic-struct-bottom = bottom field
syn-pic-struct-top-bottom = top field then bottom field
syn-pic-struct-bottom-top = bottom field then top field
syn-pic-struct-top-bottom-top = top, bottom, top repeated
syn-pic-struct-bottom-top-bottom = bottom, top, bottom repeated
syn-pic-struct-doubling = frame doubling
syn-pic-struct-tripling = frame tripling
syn-pic-struct-top-prev-bottom = top field paired with previous bottom field
syn-pic-struct-bottom-prev-top = bottom field paired with previous top field
syn-pic-struct-top-next-bottom = top field paired with next bottom field
syn-pic-struct-bottom-next-top = bottom field paired with next top field
syn-afd-box-16-9-top = letterbox 16:9 at top
syn-afd-box-14-9-top = letterbox 14:9 at top
syn-afd-box-wider-16-9 = letterbox wider than 16:9, centred
syn-afd-as-coded = active format same as coded frame
syn-afd-4-3 = 4:3 centred
syn-afd-16-9 = 16:9 centred
syn-afd-14-9 = 14:9 centred
syn-afd-4-3-sp-14-9 = 4:3 with shoot and protect 14:9 centre
syn-afd-16-9-sp-14-9 = 16:9 with shoot and protect 14:9 centre
syn-afd-16-9-sp-4-3 = 16:9 with shoot and protect 4:3 centre
syn-afd-unknown = unknown
syn-chroma-loc-left = left
syn-chroma-loc-center = centre
syn-chroma-loc-top-left = top left
syn-chroma-loc-top = top
syn-chroma-loc-bottom-left = bottom left
syn-chroma-loc-bottom = bottom
syn-counting-no-drop-no-offset = no dropping, no time_offset
syn-counting-no-drop = no dropping
syn-counting-drop-zero = dropping of count 0
syn-counting-drop-max = dropping of the last count
syn-counting-drop-two = dropping of counts 0 and 1 (drop frame)
syn-counting-drop-individual = unspecified dropping of individual counts
syn-counting-drop-unspecified = unspecified dropping of any number of counts
syn-scan-progressive = progressive
syn-scan-interlaced = interlaced
syn-scan-unknown = unknown

# Video syntax: H.264 rules (ma-h264)
syn-h264-forbidden-zero-bit = forbidden_zero_bit is { $value } instead of 0 ({ $clause }).
syn-h264-sps-reserved-zero = SPS: reserved_zero_2bits is { $value } instead of 0 ({ $clause }).
syn-h264-sps-id = SPS: seq_parameter_set_id { $value } outside the range 0 to 31 ({ $clause }).
syn-h264-sps-chroma-format = SPS: chroma_format_idc { $value } outside the range 0 to 3 ({ $clause }).
syn-h264-sps-bit-depth = SPS: bit depth (minus 8) { $value } above 6 ({ $clause }).
syn-h264-sps-frame-num-bits = SPS: log2_max_frame_num_minus4 { $value } above 12 ({ $clause }).
syn-h264-sps-poc-type = SPS: pic_order_cnt_type { $value } outside the range 0 to 2 ({ $clause }).
syn-h264-sps-poc-lsb-bits = SPS: log2_max_pic_order_cnt_lsb_minus4 { $value } above 12 ({ $clause }).
syn-h264-sps-poc-cycle = SPS: num_ref_frames_in_pic_order_cnt_cycle { $value } above 255 ({ $clause }).
syn-h264-sps-ref-frames = SPS: max_num_ref_frames { $value } above 16 ({ $clause }).
syn-h264-sps-crop = SPS: cropping larger than the picture ({ $clause }; combined offsets { $value }).
syn-h264-vui-aspect-ratio = VUI: aspect_ratio_idc { $value } is reserved ({ $clause }).
syn-h264-vui-timing = VUI: num_units_in_tick or time_scale is zero ({ $clause }; value { $value }).
syn-h264-hrd-cpb-cnt = HRD: cpb_cnt_minus1 { $value } above 31 ({ $clause }).
syn-h264-pps-id = PPS: pic_parameter_set_id { $value } outside the range 0 to 255 ({ $clause }).
syn-h264-pps-sps-missing = Slice: the PPS it activates refers to SPS { $value }, missing or out of range ({ $clause }).
syn-h264-pps-slice-groups = PPS: slice group count or type out of range (value { $value }, { $clause }).
syn-h264-pps-ref-idx = PPS: default number of reference pictures (minus 1) { $value } above 31 ({ $clause }).
syn-h264-pps-qp = PPS: initial QP or chroma QP offset { $value } out of range ({ $clause }).
syn-h264-slice-pps-missing = Slice: the PPS { $value } it refers to is missing ({ $clause }).
syn-h264-slice-type = Slice: slice_type { $value } outside the range 0 to 9 ({ $clause }).
syn-h264-slice-first-mb = Slice: first macroblock { $value } outside the picture ({ $clause }).
syn-h264-slice-idr-pic-id = Slice: idr_pic_id { $value } above 65,535 ({ $clause }).
syn-h264-slice-ref-idx = Slice: number of active reference pictures (minus 1) { $value } above 31 ({ $clause }).
syn-h264-slice-cabac-init = Slice: cabac_init_idc { $value } above 2 ({ $clause }).
syn-h264-slice-qp = Slice: slice QP { $value } out of range ({ $clause }).
syn-h264-slice-rplm = Slice: modification_of_pic_nums_idc { $value } above 3 ({ $clause }).
syn-h264-slice-mmco = Slice: memory_management_control_operation { $value } above 6 ({ $clause }).
syn-h264-slice-weight-denom = Slice: weighting denominator (log2) { $value } above 7 ({ $clause }).
syn-h264-slice-deblocking = Slice: deblocking filter parameter { $value } out of range ({ $clause }).
syn-h264-sei-size = SEI: payload size { $value } beyond the end of the unit ({ $clause }).
syn-h264-sps-redefined = SPS { $value } redefined (different content) in a picture that is not IDR ({ $clause }).

# Video syntax: HEVC rules (ma-h265)
syn-hevc-forbidden-zero-bit = forbidden_zero_bit is { $value } instead of 0 ({ $clause }).
syn-hevc-temporal-id = NAL unit header: nuh_temporal_id_plus1 { $value } not allowed for this unit type ({ $clause }).
syn-hevc-vps-reserved = VPS: vps_reserved_0xffff_16bits is { $value } instead of 65535 ({ $clause }).
syn-hevc-vps-layer-sets = VPS: vps_num_layer_sets_minus1 { $value } above 1023 ({ $clause }).
syn-hevc-vps-hrd-count = VPS: vps_num_hrd_parameters { $value } above the number of layer sets, vps_num_layer_sets_minus1 + 1 ({ $clause }).
syn-hevc-max-sub-layers = Number of sub-layers (minus 1) { $value } above 6 ({ $clause }).
syn-hevc-sps-id = SPS: sps_seq_parameter_set_id { $value } outside the range 0 to 15 ({ $clause }).
syn-hevc-sps-vps-missing = Slice segment: the SPS it activates refers to VPS { $value }, which is missing ({ $clause }).
syn-hevc-sps-chroma-format = SPS: chroma_format_idc { $value } outside the range 0 to 3 ({ $clause }).
syn-hevc-sps-size = SPS: picture dimension { $value } is zero or not a multiple of the minimum coding block size ({ $clause }).
syn-hevc-sps-conf-win = SPS: conformance window larger than the picture ({ $clause }; summed offsets { $value }).
syn-hevc-sps-bit-depth = SPS: bit depth (minus 8) { $value } above 8 ({ $clause }).
syn-hevc-sps-poc-lsb-bits = SPS: log2_max_pic_order_cnt_lsb_minus4 { $value } above 12 ({ $clause }).
syn-hevc-sps-ctb-size = SPS: CTB size (log2) { $value } outside the range 4 to 6 ({ $clause }).
syn-hevc-sps-st-rps-count = SPS: num_short_term_ref_pic_sets { $value } above 64 ({ $clause }).
syn-hevc-st-rps = Short-term reference picture set: picture count or prediction index { $value } out of range ({ $clause }).
syn-hevc-sps-lt-count = SPS: num_long_term_ref_pics_sps { $value } above 32 ({ $clause }).
syn-hevc-vui-timing = VUI: vui_num_units_in_tick or vui_time_scale is zero ({ $clause }; value { $value }).
syn-hevc-hrd-cpb-cnt = HRD: cpb_cnt_minus1 { $value } above 31 ({ $clause }).
syn-hevc-pps-id = PPS: pps_pic_parameter_set_id { $value } outside the range 0 to 63 ({ $clause }).
syn-hevc-pps-sps-missing = Slice segment: the PPS it activates refers to SPS { $value }, missing or out of range ({ $clause }).
syn-hevc-pps-ref-idx = PPS: default number of reference pictures (minus 1) { $value } above 14 ({ $clause }).
syn-hevc-pps-qp = PPS: initial QP or chroma QP offset { $value } out of range ({ $clause }).
syn-hevc-pps-tiles = PPS: tile layout larger than the picture (value { $value }, { $clause }).
syn-hevc-pps-parallel-merge = PPS: log2_parallel_merge_level_minus2 { $value } beyond the CTB size ({ $clause }).
syn-hevc-pps-chroma-qp-list = PPS: chroma_qp_offset_list_len_minus1 { $value } above 5 ({ $clause }).
syn-hevc-slice-pps-missing = Slice segment: the PPS { $value } it refers to is missing ({ $clause }).
syn-hevc-slice-address = Slice segment: slice_segment_address { $value } outside the picture ({ $clause }).
syn-hevc-slice-type = Slice segment: slice_type { $value } outside the range 0 to 2 ({ $clause }).
syn-hevc-slice-irap-type = Slice segment: slice_type { $value } in an IRAP picture, which only allows I (2) ({ $clause }).
syn-hevc-slice-ref-idx = Slice segment: number of active reference pictures (minus 1) { $value } above 14 ({ $clause }).
syn-hevc-slice-lt-count = Slice segment: number of long-term reference pictures { $value } out of range ({ $clause }).
syn-hevc-slice-weight-denom = Slice segment: weight denominator (log2) { $value } outside the range 0 to 7 ({ $clause }).
syn-hevc-slice-merge-cand = Slice segment: five_minus_max_num_merge_cand { $value } above 4 ({ $clause }).
syn-hevc-slice-qp = Slice segment: slice QP { $value } out of range ({ $clause }).
syn-hevc-slice-entry-points = Slice segment: entry point count or size { $value } out of range ({ $clause }).
syn-hevc-sei-size = SEI: payload size { $value } beyond the end of the unit ({ $clause }).
syn-hevc-vps-redefined = VPS { $value } redefined (different content) in a picture that is not IRAP ({ $clause }).
syn-hevc-sps-redefined = SPS { $value } redefined (different content) in a picture that is not IRAP ({ $clause }).

# Video syntax: MPEG-2 rules (ma-mpeg2v)
syn-mpeg2-marker-bit = marker_bit is { $value } instead of 1 ({ $clause }).
syn-mpeg2-seq-size = Sequence header: picture dimension { $value } is zero ({ $clause }).
syn-mpeg2-aspect-ratio = Sequence header: aspect_ratio_information { $value } is forbidden or reserved ({ $clause }).
syn-mpeg2-frame-rate = Sequence header: frame_rate_code { $value } is forbidden or reserved ({ $clause }).
syn-mpeg2-profile-level = Sequence extension: reserved profile or level in profile_and_level_indication { $value } ({ $clause }).
syn-mpeg2-chroma-format = Sequence extension: chroma_format { $value } is reserved ({ $clause }).
syn-mpeg2-extension-id = Extension: extension_start_code_identifier { $value } is reserved ({ $clause }).
syn-mpeg2-extension-place = Extension { $value } received where the standard does not allow it ({ $clause }).
syn-mpeg2-picture-type = Picture header: picture_coding_type { $value } is forbidden or reserved ({ $clause }).
syn-mpeg2-f-code = Picture coding extension: f_code { $value } is forbidden or reserved ({ $clause }).
syn-mpeg2-picture-structure = Picture coding extension: picture_structure { $value } is reserved ({ $clause }).
syn-mpeg2-quantiser-scale = Slice: quantiser_scale_code { $value } is forbidden ({ $clause }).
syn-mpeg2-slice-position = Slice: vertical position { $value } beyond the picture height in macroblocks ({ $clause }).
syn-mpeg2-time-code = GOP: time_code out of range (value { $value }, { $clause }).
syn-mpeg2-seq-changed = Sequence header differs from the previous one without a sequence_end_code in between (new value { $value }, { $clause }).

# Video syntax: MPEG-2 interpretations (ma-mpeg2v)
syn-mpeg2-top-field = top field
syn-mpeg2-bottom-field = bottom field
syn-mpeg2-frame-picture = frame picture
syn-mpeg2-vbv-delay-none = no delay given: VBV buffer filled at the maximum rate until full

# Engine API errors (ma-engine)
api-no-session = No file is open.
api-session-closed = The file in question has been closed: the answer no longer applies.
api-not-ready = Data not available yet: try again once the running analysis has progressed.
api-not-ready-au-not-loaded = Picture bytes not loaded yet: request its syntax first.
api-unknown-video = Unknown video track { $video }.
api-unknown-frame = { $order ->
    [pres] Unknown frame { $index } (presentation order) in video track { $video }.
   *[decode] Unknown frame { $index } (decoding order) in video track { $video }.
}
api-unknown-job = Unknown or already forgotten job.
api-invalid-request = Invalid request: field “{ $field }” is incorrect.
api-cancelled = Job cancelled.
api-io-truncated = The file was truncated while being read.
api-io-modified = The file has changed since it was opened (still being recorded, or written again). Open it again to analyse it.
api-io-discarded = The file's working data has been deleted (file closed).
api-io-not-found = File or folder not found.
api-io-access-denied = Access denied: insufficient permissions on the file or its folder.
api-io-other = Input/output error on the file.
api-io-is-directory = The path is a folder: choose a file name.
api-io-opened-media = This file is part of the open content: the export would have replaced it. Nothing was written; choose another name.
api-unsupported-empty-file = The file is empty: nothing to analyze.
api-unsupported-unrecognized = Unrecognized or unsupported format.
api-unsupported-no-video = No video stream in this file.
api-unsupported-no-transport = Analysis not possible: this file is not a transport stream (raw elementary stream).
api-unsupported-not-reference-video = Alignment not possible: no program declares this video track.
api-unsupported-no-reference-frame = No picture at the same instant in the reference video of the program: alignment not possible for this picture.
api-unsupported-codec = Video codec or profile not supported by the decoder.
api-unsupported-no-syntax = Syntax not available for this file format.
api-unsupported-path-not-utf8 = File path not supported: it is not valid UTF-8 text.
api-unsupported-encrypted = Encrypted variant: its pictures are indexed and can be navigated, but are never decoded.
api-unsupported-not-ott = Request only available for manifests: the open content is not one, or no variant is open.
api-unsupported-not-mp4 = Request only available for MP4 (ISO BMFF) files: the open content is not one.
api-unsupported-not-fragment = An initialization segment can only be designated for a fragment opened on its own.
api-unsupported-not-copied = Not in the local copy: this variant, rendition or Representation has no file in the copy (not selected, impossible to copy, copy failed, or files removed since). To analyze it, open the original manifest or make the copy again.
api-settings-changed = The settings changed since they were read: nothing was written, read them again and retry.
api-internal = Internal engine error.
api-not-decodable-before-first-rap = Picture not decodable: it precedes the first random access point.
api-not-decodable-leading-of-first-rap = Picture not decodable: it depends on missing pictures, before the first random access point.
api-not-decodable-broken-link = Picture not decodable: it depends on pictures replaced at a splice (broken link).
api-not-decodable-out-of-range = Picture not decodable: picture number outside the file.
api-not-decodable-start-lost = Picture not decodable: its start was not read, and what remains cannot be decoded.
api-not-decodable-absent-segment = Picture not decodable: it may depend on pictures of a missing segment.
api-not-decodable-missing-reference = { $missing ->
    [unknown] Picture not decodable: it may depend on a lost or damaged picture.
   *[other] Picture not decodable: it may depend on picture { $missing }, lost or damaged.
}

# Picture decoding (ma-engine)
decode-failed = The decoder could not render the picture.
decode-ambiguous = Picture cannot be identified: several pictures of the stream carry the same timestamp.
decode-fallback = Hardware decoding failed: switched to software decoding ({ $detail }).

# Settings (ma-engine)
settings-invalid = The settings file { $file } is unreadable: defaults are used, the file was kept as { $kept_as }.
settings-newer-version = The settings file comes from a newer version (version { $version }): defaults are used, the file was kept as { $kept_as }.
settings-clamped = Setting { $key } is out of range ({ $value }): brought back to the limit.
settings-write-failed = Cannot write the settings file { $file } ({ $kind ->
    [access_denied] access denied
    [not_found] file or folder not found
    [is_directory] the path is a folder
   *[other] input/output error
}): changes are kept until the application is closed.
settings-unknown-codes = { $kept ->
    [0] Setting { $key }: { $count } unknown code(s) and no known code; the default value is used.
   *[other] Setting { $key }: { $count } unknown code(s) ignored.
}

# Lifecycle (ma-engine)
lifecycle-cleanup-unsafe = Working folder { $dir } is not safe (permissions too broad, another owner, or a link): fix its permissions; it will not be cleaned up until then.
lifecycle-cleanup-refused = Working folders or files not cleaned up, access denied: { $count } (retried at the next cleanup).
lifecycle-cleanup-unreadable = Working folders or files unreadable, not cleaned up: { $count } (retried at the next cleanup).
lifecycle-cleanup-failed = Files in the working folder not deleted: { $count } (retried at the next cleanup).
lifecycle-cleanup-removed = Files left by a previous session deleted from the working folder: { $count }.
lifecycle-remove-failed = Working files of the closed file not deleted: { $count } (deleted at the next startup).
lifecycle-threads-stuck = Engine shutdown: { $count } worker thread(s) still busy, left running in the background: { $threads }.
lifecycle-param-units-unknown = Units of the parameter set in frame { $carrier } (track { $video }) not located in their frame: read failed ({ $cause }).
lifecycle-search-rebuild-failed = The report search could not be rebuilt in the chosen language ({ $cause ->
    [io] input/output error
    [store] database error
    [cancelled] database stopped during the rebuild
   *[internal] internal error
}): it stays in the previous language (retried at the next language change).

# Report text export (ma-engine)
export-report-title = Analysis report: { $file }
export-report-date = Export date (UTC): { $date }
export-report-filter = Filter: { $filter }
export-report-filter-none = Filter: none (all messages)
export-report-arrival = Arrival time: { $arrival ->
   *[estimated] estimated from the PCRs
}
export-report-check = Video conformance check{ $scope ->
    [pid] {" "}(PID { $video })
    [track] {" "}(track { $video })
   *[only] {""}
}: { $state ->
    [remote_media] not run (remote file: started on demand)
    [on_demand] not run (started on demand)
    [software_decoding] not run (no hardware decoding: started on demand)
    [conformance_off] not run (started on demand)
    [no_rule] not run (every rule is turned off in the settings)
    [index_incomplete] not run (indexing stopped before the end)
    [waiting] not run yet
    [running] running at export time ({ $percent }%)
    [cancelled] cancelled at { $percent }%
    [failed] failed at { $percent }%
   *[off] not run
}
export-frame-track = { $frame } (track { $track })
export-report-counts = Messages: { $errors ->
        [one] { $errors } error
       *[other] { $errors } errors
    }, { $warnings ->
        [one] { $warnings } warning
       *[other] { $warnings } warnings
    }, { $infos ->
        [one] { $infos } info message
       *[other] { $infos } info messages
    }
export-filter-severities = types { $values }
export-filter-families = families { $values }
export-filter-sub-families = subfamilies { $values }
export-filter-pids = PIDs { $values }
export-filter-no-pid = no PID
export-filter-ids = identifiers { $values }
export-filter-separator = { "; " }
export-filter-text = text “{ $text }”
export-filter-manifest = line { $line } of { $playlist }
export-playlist-master = Master
export-playlist-variant = Variant { $number }
export-playlist-rendition = Rendition { $number }
export-rendition-audio = Audio
export-rendition-video = Video
export-rendition-subtitles = Subtitles
export-rendition-closed-captions = Closed captions
export-rendition-lang = { $kind } { $language }
export-col-type = Type
export-col-family = Family
export-col-sub-family = Subfamily
export-col-frame = Frame
export-col-offset = Position
export-col-description = Description
export-arrival-estimated = (arrival time estimated from the PCRs)
export-severity-error = Error
export-severity-warning = Warning
export-severity-info = Information
export-family-file = File
export-family-transport = Transport
export-family-video = Video
export-family-decode = Decoding
export-family-tr101290 = TR 101 290
export-family-syntax = Syntax
export-family-hls = HLS
export-family-mp4 = MP4
export-family-dash = DASH

# View content export (ma-engine)
export-view-title-structure = Structure: { $file }
export-view-title-syntax-tree = Syntax tree of frame { $decode_idx } (decoding order) of track { $video }: { $file }
export-view-title-frame-data = Sequence and picture data of frame { $decode_idx } (decoding order) of track { $video }: { $file }
export-view-title-tr-summary = TR 101 290 summary: { $file }
export-view-title-tr-summary-pids = TR 101 290 summary (PIDs { $pids }): { $file }
export-view-title-bitrates = Bitrates (sliding window of { $window_ms } ms): { $file }
export-view-decimal-separator = { "." }
export-view-list-separator = { ", " }
export-view-col-id = Identifier
export-view-col-kind = Kind
export-view-col-pid = PID
export-view-col-program = Program
export-view-col-stream-type = stream_type
export-view-col-codec = Codec
export-view-col-state = State
export-view-col-errors = Errors
export-view-col-warnings = Warnings
export-view-col-tree = Tree
export-view-col-unit = Unit
export-view-col-name = Element
export-view-col-idx = Indices
export-view-col-bit-offset = Offset (bits)
export-view-col-bit-len = Length (bits)
export-view-col-value = Value
export-view-col-interp = Interpretation
export-view-col-fault-id = Fault
export-view-col-fault-clause = Clause
export-view-col-scope = Scope
export-view-col-key = Field
export-view-col-indicator = Indicator
export-view-col-checks = Checks
export-view-col-total = Occurrences
export-view-col-first-packet = First packet
export-view-col-first-offset = First offset
export-view-col-last-packet = Last packet
export-view-col-last-offset = Last offset
export-view-col-packets = Packets
export-view-col-share = Share
export-view-col-mean-bps = Mean bitrate (bit/s)
export-view-col-min-bps = Minimum bitrate (bit/s)
export-view-col-max-bps = Maximum bitrate (bit/s)
export-view-key-video = Track
export-view-key-decode-idx = Number (decoding order)
export-view-key-pres-idx = Number (presentation order)
export-view-key-time = Time (90 kHz)
export-view-key-entry-picture = Picture type (index)
export-view-key-rap = Random access point
export-view-key-leading = Leading picture
export-view-key-size = Size (bytes)
export-view-key-pic-picture = First slice type
export-view-key-nal-unit-name = NAL unit type name
export-view-key-structure = Structure
export-view-key-scan = Scan
export-view-key-slices = Slices
export-view-key-tiles = Tiles
export-view-key-param-sets = Parameter sets present
export-view-key-timecode = Timecode
export-view-key-profile = Profile
export-view-key-level = Level
export-view-key-tier = Tier
export-view-key-width = Width
export-view-key-height = Height
export-view-key-coded-width = Coded width
export-view-key-coded-height = Coded height
export-view-key-frame-rate = Frame rate
export-view-key-sar = Sample aspect ratio
export-view-key-dar = Display aspect ratio
export-view-key-chroma = Chroma format
export-view-key-bit-depth-luma = Luma bit depth
export-view-key-bit-depth-chroma = Chroma bit depth
export-view-key-ctb-size = CTB size
export-view-kind-transport-stream = Transport stream
export-view-kind-program = Program
export-view-kind-raw-es = Video elementary stream
export-view-kind-other = Other format
export-view-kind-manifest = Manifest
export-view-kind-variant = Variant
export-view-kind-rendition = Rendition
export-view-kind-video = Video
export-view-kind-audio = Audio
export-view-kind-subtitles = Subtitles
export-view-kind-teletext = Teletext
export-view-kind-data = Data
export-view-node-error = Error
export-view-node-warning = Warning
export-view-node-ok = OK
export-view-node-pending = Pending
export-view-node-partial = Incomplete copy
export-view-tree-active = Active sets
export-view-tree-picture = Picture
export-view-scope-sequence = Sequence
export-view-scope-picture = Picture
export-view-indicator-pending = Not evaluated yet
export-view-indicator-correct = Correct
export-view-indicator-not-evaluable = Not evaluable
export-view-indicator-warning = Warning
export-view-indicator-error = Error
export-view-indicator-disabled = Disabled
export-view-opaque = Not detailed
export-view-multiplex = Multiplex
export-view-rap-none = None
export-view-rap-recovery = Recovery point (SEI)
export-view-rap-intra = I picture (MPEG-2)
export-view-leading-none = No
export-view-leading-skippable = Depends on the previous access point (RASL)
export-view-leading-decodable = Decodable on its own (RADL)
export-view-structure-frame = Frame
export-view-structure-top-field = Top field
export-view-structure-bottom-field = Bottom field
export-view-structure-field-pair = Field pair
export-view-scan-progressive = Progressive
export-view-scan-interlaced = Interlaced
export-view-scan-unknown = Unknown
export-view-chroma-monochrome = Monochrome

# Network sources (ma-net)
net-unreachable = Server unreachable: { $url } ({ $detail }).
net-timeout = Timed out: the server stopped responding ({ $url }, { $detail }).
net-status = The server refused the request: HTTP status { $status } ({ $url }, { $detail }).
net-certificate = Certificate rejected: the secure connection could not be verified ({ $url }, { $detail }).
net-protocol = Invalid or interrupted server response ({ $url }, { $detail }).
net-too-large = Resource too large to read in one piece: more than { $limit } bytes (server without partial reads, or response over the limit) ({ $url }).
net-cancelled = Request cancelled ({ $url }).
net-refused = Resource refused: a playlist read over the network can only designate an HTTP or HTTPS resource, not a local file ({ $url }).
net-not-copied = { $why ->
    [pending] Not received yet, the local copy was interrupted: { $url }
    [not_media] Not in the local copy, the server gave a manifest instead of media: { $url }
    [unreadable] Not in the local copy, the playlist received is unreadable: { $url }
    [place] Not in the local copy, its file could not be written: { $url }
    [uncopiable] Not in the local copy, its Representation cannot be copied: { $url }
   *[unlisted] Not in the local copy: { $url }
}. Nothing was requested from the server.
net-copy-altered = Local copy modified: the file of { $url } is missing, unreadable or has changed. Start the same copy again to repair it.
net-tls-insecure = Certificate ignored for { $host }: the connection is not verified ("Ignore certificate errors" option; ignored error: { $detail }).

# Resource download (ma-engine, NET.DL.01)
download-no-space = Not enough space for the download: { $needed } bytes needed, { $free } available at the destination (disk, or maximum working folder size).
download-no-dir = Downloads folder not found: "{ $dir }" does not exist.
download-dir-unknown = Downloads folder not found: it could not be determined. Choose the workspace as the destination.
download-length-mismatch = Download interrupted: { $received } bytes received out of { $expected } announced; the partial file is deleted.
download-stalled = Download interrupted: no data received for { $ms } ms (network settings read timeout); the partial file is deleted.
download-is-playlist = This address is { $kind ->
        [dash] a DASH manifest: it opens directly from the server, or through the DASH local copy (MPD and segments)
        [hls] an HLS playlist: it opens directly from the server, or through the HLS local copy (playlist and segments)
       *[other] a playlist or a manifest: it opens directly from the server
    }, not as a single downloaded file. The downloaded file is deleted.
download-link = Copy not possible: nothing is written, because “{ $path }” is a symbolic link { $outside ->
        [yes] that leads outside the destination folder
       *[no] that the copy does not follow
    }. Replace this link with a real folder, or choose another destination.
download-occupied = Copy not possible: “{ $path }” { $folder ->
        [yes] is a folder that the copy cannot replace; it was not moved. Move it, or choose another destination.
       *[no] already exists and was not replaced: nothing proves that the copy wrote it as it is (file modified, from elsewhere, or copy moved without its dates). Delete or move it, then start the copy again, or choose another destination.
    }
download-copy-busy = Copy not possible: another copy is already being written to “{ $path }”. Wait for it to finish, or cancel it.
download-mount = Copy not possible: another disk is mounted on “{ $path }”, inside the copy. Unmount it, or choose another destination.
download-lost-playlist = Copy not possible: the copy already in “{ $path }” needs the playlist { $url }, which the server no longer returns ({ $cause ->
        [status] HTTP status { $status }
        [unreachable] server unreachable
        [timeout] timed out
        [certificate] certificate refused
        [refused] address refused: too long, or neither HTTP nor HTTPS
        [page] it sends something else instead
       *[other] unreadable response
    }). Try again later, move that copy, or choose another destination.
download-manifest-budget = Copy not possible: { $cause ->
        [rewrite] { $kind ->
            [dash] the rewritten MPD exceeds the manifest writing budget.
           *[hls] a rewritten playlist exceeds the manifest writing budget.
        }
        [uris] a playlist line carries too many URIs.
        [uris_element] an MPD element carries too many URIs.
        [plan] the copy plan (addresses and local paths) exceeds the manifest budget.
        [dirs] the copy would create too many folders.
        [representations] the MPD carries too many Representations (at most { $reps }).
       *[other] { $kind ->
            [dash] the MPD exceeds the manifest reading budget (at most { $text } bytes of text and { $segments } segments).
           *[hls] the playlists exceed the manifest reading budget (at most { $playlists } playlists, { $text } bytes of text and { $segments } segments).
        }
    }{ $fewer ->
        [yes] {" "}{ $kind ->
            [dash] Choose fewer Representations.
           *[hls] Choose fewer variants.
        }
       *[no] {""}
    }
download-location-refused = Copy not possible: the path of the chosen folder { $cause ->
        [cut] contains “{ $character }”. FFmpeg cuts the path at this character: the copy would be unreadable
        [ampersand] contains an “&” that FFmpeg reads differently from the disk: the copy would be unreadable
        [character] contains the character “{ $character }”, which FFmpeg reads differently from the disk: the copy would be unreadable
        [identifier] contains a DASH template identifier (a name between two dollar signs), which FFmpeg replaces: the copy would be unreadable
       *[dots] contains a folder that reads as “.” or “..”: the copy would be unreadable
    }. Choose another destination.
download-done = Download finished: { $path } ({ $bytes } bytes).

# HLS playlist reading (ma-hls)
hls-not-a-playlist = This text is not an HLS playlist: the first line is not #EXTM3U.
hls-unknown-tag = Unknown tag ignored: { $tag }.
hls-malformed-attribute = Malformed value: { $attribute } = { $value } ({ $tag }).
hls-missing-attribute = Required element missing: { $attribute } ({ $tag }).
hls-version-too-low = { $feature } requires EXT-X-VERSION { $required } or later; the playlist declares version { $version }.
hls-extinf-over-target = Segment duration { $duration } s exceeds the target duration ({ $target } s) once rounded.
hls-live-playlist = Live playlist (no EXT-X-ENDLIST, or of type EVENT): only the segments listed when it was read are analyzed.
hls-encrypted = Encrypted content ({ $method }): it is not decrypted. Key: { $key_uri ->
    [none] not given
   *[other] { $key_uri }
}{ $keyformat ->
    [none] {""}
   *[other] , KEYFORMAT { $keyformat }
}{ $drm ->
    [none] {""}
   *[other] {""} (DRM { $drm })
}.
hls-daterange-invalid = Invalid EXT-X-DATERANGE ({ $id ->
    [none] without ID
   *[other] ID { $id }
}): { $reason ->
    [missing-id] ID missing
    [missing-start-date] START-DATE missing
    [end-before-start] END-DATE before START-DATE
    [negative-planned-duration] negative PLANNED-DURATION
   *[negative-duration] negative DURATION
}.
hls-cue-unmatched = { $kind ->
    [scte35] SCTE35-OUT without SCTE35-IN of the same ID ({ $id })
   *[cue] EXT-X-CUE-OUT without EXT-X-CUE-IN
}: break never returns.
hls-group-missing = Group { $attribute } "{ $group }" referenced by the variant but defined by no EXT-X-MEDIA of that type.
hls-gap-segments = { $count } segment(s) declared absent by EXT-X-GAP: neither read nor checked.
hls-invalid-uri = URI that cannot be resolved against the playlist location: { $value }.
hls-mixed-playlist = Master playlist and media playlist tags mixed: read as a master playlist.
hls-findings-capped = Message { $message } too frequent: { $omitted } further occurrence(s) not kept.
hls-too-many-entries = Playlist too long: { $omitted } { $kind ->
    [segments] segment(s)
    [dateranges] EXT-X-DATERANGE tag(s)
    [cues] EXT-X-CUE tag(s)
    [variants] variant(s)
    [iframe-variants] I-frame variant(s)
    [renditions] rendition(s)
   *[session-keys] session key(s)
} dropped beyond { $limit }; the first ones are still analyzed.

# ISO BMFF reading: box tree (ma-bmff)
mp4-box-truncated = Truncated box: { $size } bytes declared, { $available } present before the end of the file or segment.
mp4-box-overflow = Box overflowing its parent ({ $parent }); reading resumes at the parent.
mp4-box-size-invalid = Invalid box size ({ $size } bytes, less than its header); the rest of the parent is not read.
mp4-box-header-truncated = Box header cut by the end of the file or segment: { $needed } bytes expected, { $available } present.
mp4-box-remnant = { $size } byte(s) left at the end of the parent box, too few for a box; they are not read.
mp4-box-limit = Reading limit reached ({ $kind ->
    [depth] depth
   *[boxes] number of boxes
}: { $limit }); the rest of the branch is not read.
mp4-codec-unsupported = Video track { $track } in { $format } format, which the analyzer does not read: it is listed without pictures.
mp4-samples-beyond-file = Track { $track } cut short: its samples run past the end of the file from sample { $sample } on ({ $announced } announced); the samples before remain readable.
mp4-samples-beyond-segment = Track { $track }: { $count } sample(s) run past the end of their segment, shorter than declared; they are dropped, reading resumes at the next segment.
mp4-head-units-limit = Analyzer limit reached on track { $track }: more than { $limit } units before the first slice of sample { $sample }; its picture type stays unknown.
mp4-param-sets-limit = Analyzer limit reached on track { $track }: { $limit } parameter sets kept; the following ones are not kept.
mp4-presentation-order = Track { $track }: pictures reordered beyond the analyzer window ({ $window } samples); from here on, presentation order no longer follows the timestamps.
mp4-sample-entry-invalid = Track { $track }: sample { $sample } refers to entry { $entry }, which is missing or of another codec; its pictures are neither analyzed nor decoded.
mp4-encrypted = Track { $track } is encrypted (scheme { $scheme }, { $kid_known ->
    [0] no default KID
   *[other] default KID { $kid }
}); { $known_systems ->
    [0] no DRM system recognized in the pssh boxes
   *[other] DRM systems recognized in the pssh boxes: { $systems }
}{ $unknown_systems ->
    [0] {""}
   *[other] , plus { $unknown_systems } unknown system(s)
}. Nothing is decrypted: { $part ->
    [part] the encrypted part of the track is neither decoded, analyzed for syntax, nor indexed; its clear frames stay readable
   *[all] the whole track is neither decoded nor analyzed for syntax, clear samples included; a video is indexed from its tables only (access points from stss; picture types and GOPs not read)
}.
mp4-track-id-duplicate = Two tracks share ID { $track }: only the first is read, the other is set aside.
mp4-no-video = No video track the analyzer reads: the file is opened without pictures; its { $tracks } other track(s) are listed with their units.
mp4-track-order = Track { $track }: sample { $sample } goes back in time beyond the analyzer window ({ $window } samples); alignments shown as complete before the end of indexing may have missed it.
mp4-too-many-fragments = Analyzer limit reached: the fragment list stops at { $limit } fragments; the following fragments are indexed but not listed.
mp4-fragments-without-mvex = Non-conforming file: { $fragments } fragment(s) (moof) without a fragmented-movie declaration (mvex) in the moov; only the moov samples are read, the fragments are ignored.
mp4-video-tracks-limit = Analyzer limit reached: { $tracks } video tracks; { $limit } are indexed frame by frame (clear ones first, then encrypted ones, in file order), the others are listed without a frame index.
mp4-init-change-track = New init: { $reason ->
        [codec] video track { $track } changes codec; its following frames are indexed in the new codec.
        [unsupported] video track { $track } switches to a codec the analyzer does not read; its following frames are not indexed.
        [encrypted] video track { $track }, in the clear until then, is encrypted; its clear frames stay readable, those of the encrypted part are not indexed.
        [config] track { $track } changes codec; its new configuration is applied.
        [new] track { $track } appears without being in the movie; its samples are not indexed.
        [entries] analyzer limit reached, more than { $limit } sample entries for video track { $track }; frames of the new entries are not read.
       *[absent] track { $track } is no longer there; its following samples are not indexed.
    }
mp4-events-capped = Analyzer limit reached: more than { $max } MP4 events (emsg, emib) in the file; the following ones are not recorded.
mp4-events-unsettled = Analyzer limit reached: more than { $limit } MP4 events are waiting to be placed against the frames; the oldest ones are marked unplaced without waiting for the end of indexing, wrongly if they fall on a frame read later.
mp4-event-bytes-capped = Analyzer limit reached: more than { $limit } bytes of event track samples read in the file; the following samples are not read and their events are not recorded.
mp4-event-sample-invalid = Event track { $track }: sample { $sample } cannot be read (box other than emib or emeb, truncated, or string without terminator); its events are not recorded.
mp4-event-sample-too-large = Analyzer limit reached: sample { $sample } of event track { $track } is { $size } bytes, beyond the { $limit } bytes read at most; its events are not recorded.
mp4-fragment-no-init = Fragment opened without its initialization segment: its boxes, fragments and events are read, but no picture can be without it (track(s) { $tracks }). Designate its initialization segment to see the pictures.
mp4-init-incompatible = Initialization segment refused: { $reason ->
        [not-init] it is not an initialization segment (a fragmented-movie moov at its start, with no samples after it, is expected).
        [unknown-track] track { $track } of the fragment is not declared in it.
        [codec] the video codec of track { $track } is not supported.
        [codec-mismatch] the codec it declares for track { $track } does not match the samples of the fragment.
        [fragment-too-large] the fragment is { $size } bytes long; reread with an init, a fragment is read whole, at most { $limit } bytes.
       *[unreadable] it could not be read (too large, cut or unreadable).
    } The fragment stays open.
mp4-sample-limit = Analyzer limit reached on track { $track }: { $limit } samples read out of { $announced } announced; the rest is not read.
mp4-box-read-limit = Box too large to be read whole ({ $size } bytes): only the first { $limit } bytes are used.
mp4-count-limit = Analyzer limit reached ({ $kind ->
    [tracks] tracks
    [sample-entries] sample entries
    [track-fragments] track fragments
    [child-boxes] child boxes of a moof or traf
    [emsg] emsg boxes
    [sidx] sidx boxes
    [pssh] pssh boxes
    [event-boxes] event boxes (emib)
    [chunks] chunks compared for sample overlaps
    [sidx-references] sidx references awaiting their fragments
    [emsg-events] distinct emsg events compared
   *[parameter-sets] parameter sets
}: { $limit }); the following ones are ignored.

# MP4 conformance checks (ma-bmff, check_movie)
mp4-box-missing = Mandatory box missing: { $kind } { $parent ->
    [top] at the top level of the file
   *[other] in { $parent }
}.
mp4-box-duplicate = Duplicate { $kind } box where only one is allowed ({ $count } extra); only the first is read.
mp4-box-version-unknown = Unknown version { $version } for the { $kind } box; it is read as the latest known version.
mp4-box-flags-unknown = Unknown flags for the { $kind } box (value { $flags }); they are ignored.
mp4-sample-count-mismatch = Track { $track }: { $table } counts { $count } sample(s), the size table announces { $expected }.
mp4-sample-out-of-file = Track { $track }: sample { $sample } runs past the end of the file ({ $count } sample(s) of { $announced } announced).
mp4-sample-outside-mdat = Track { $track }: sample { $sample } is not (entirely) inside a media data box (mdat) ({ $count } in all on the track).
mp4-sample-overlap = Track { $track }: sample { $sample } overlaps sample { $other_sample } of track { $other_track } ({ $count } overlapping chunk(s) on the track).
mp4-stss-out-of-range = Track { $track }: the sync sample table (stss) lists sample { $sample }, outside the track's { $samples } samples ({ $count } entry(ies) out of range).
mp4-dts-not-increasing = Track { $track }: the decoding time of sample { $sample } is not later than the previous one (zero duration in stts; { $count } in all on the track).
mp4-negative-pts = Track { $track }: sample { $sample } has a negative presentation time (composition offset), with no edit list to compensate ({ $count } in all on the track).
mp4-data-external = Track { $track }: its samples are in another file (external data reference, dref); their location is not checked.
mp4-elst-beyond-track = Track { $track }: edit list entry { $entry } goes past the end of the track's media.
mp4-elst-rate-unsupported = Track { $track }: edit list entry { $entry } has rate { $rate }; it is played at rate 1.
mp4-elst-partial = Track { $track }: edit list only partly supported ({ $entries ->
    [0] no normal entry); only the leading empty entries are applied, the media is presented from its start.
    [1] empty entry after the normal one); only the normal entry is applied.
   *[other] { $entries } normal entries); only the first normal entry is applied.
}

# Fragment, CMAF and emsg checks (ma-bmff, FragmentChecker)
mp4-mfhd-not-increasing = Fragment { $fragment }: sequence number (mfhd) { $sequence }, not greater than the previous fragment's ({ $previous }).
mp4-tfdt-gap = Fragment { $fragment }, track { $track }: the base decode time (tfdt) is { $found }, while the track's previous fragment ends at { $expected }: difference of { $delta } ticks (positive: gap, negative: overlap), beyond the one-tick tolerance.
mp4-trun-outside-mdat = Fragment { $fragment }, track { $track }: { $count } trun sample(s) are not entirely inside the media data box (mdat) following the moof.
mp4-tfhd-unknown-track = Fragment { $fragment }: the tfhd refers to track { $track }, which is not in the moov.
mp4-sidx-mismatch = Fragment { $fragment }: reference { $reference } of the segment index (sidx) does not match the fragments it covers ({ $field ->
    [size] its size does not end at the end of a fragment
    [duration] its duration differs from that of the track's samples
   *[sap] access point announced, but the first sample is not a sync sample
}).
mp4-cmaf-multiple-tracks = Fragment { $fragment }: { $count } track fragments (traf); CMAF allows only one per fragment.
mp4-cmaf-multiple-fragments = Fragment { $fragment }: second fragment or chunk in the same segment; the CMAF segment is split into several fragments or chunks.
mp4-cmaf-not-sap = Fragment { $fragment }, track { $track }: the segment does not start with a sync sample (access point), as CMAF requires.
mp4-cmaf-tfdt-missing = Fragment { $fragment }, track { $track }: base decode time (tfdt) missing, required by CMAF.
mp4-cmaf-init-has-samples = Track { $track }: the CMAF initialization segment carries { $count } sample(s); it must carry none.
mp4-cmaf-emsg-after-moof = Fragment { $fragment }: emsg box after the segment's first moof; CMAF requires it before.
mp4-emsg-version-unknown = Fragment { $fragment }: emsg box of unknown version { $version }; its fields are not read.
mp4-emsg-scheme-empty = Fragment { $fragment }: emsg box without a scheme (empty scheme_id_uri).
mp4-emsg-timescale-zero = Fragment { $fragment }: emsg box with a zero timescale; its time and duration have no unit.
mp4-emsg-misplaced = Fragment { $fragment }: emsg box after the segment's first moof; it must precede it (ISO/IEC 23009-1).
mp4-emsg-conflict = Fragment { $fragment }: emsg box with the same scheme ({ $scheme }), value and ID ({ $id }) as an earlier one, but different data.

# Declared vs measured (ma-open, M8c): what the MP4 declares compared with what the stream measures
mp4-decl-sync-not-rap = Track { $track }: { $field } declares sample { $sample } as sync ({ $declared }), but the stream has no access point there (picture { $measured }, NAL type { $nal_type }); { $count } such sample(s) for { $field } in the period.
mp4-decl-rap-not-sync = Track { $track }: sample { $sample } is an access point in the stream ({ $measured }), but { $field } does not declare it as sync ({ $declared }); { $count } such sample(s) for { $field } in the period.
mp4-decl-config-field = Track { $track }: the codec configuration declares { $field } = { $declared }, the stream has { $measured }.
mp4-decl-param-set = Track { $track }: parameter set { $kind } { $id } of the sample entry differs from the stream's ({ $field }: declared { $declared }, measured { $measured }); { $count } occurrence(s).
mp4-decl-dims = Track { $track }: declared dimension { $field } = { $declared }, the stream has { $measured }.
mp4-decl-pasp = Track { $track }: declared pixel aspect ratio (pasp, { $field }) { $declared }, the stream has { $measured }.
mp4-decl-colr = Track { $track }: declared colour (colr) { $field } = { $declared }, the stream has { $measured }.
mp4-decl-duration = Track { $track }: duration declared by { $field } is { $declared } ms ({ $declared_ticks } ticks), the samples last { $measured } ms ({ $measured_ticks } ticks, timescale { $timescale }).
mp4-decl-elst-not-on-sample = Track { $track }: video edit list entry { $entry } starts at media time { $declared } ({ $field }, track timescale), which is not the composition time of any sample; the nearest sample is composed at { $measured }.
mp4-decl-bitrate = Track { $track }: declared bit rate { $field } ({ $source }) is { $declared } bit/s, measured bit rate is { $measured } bit/s, a difference beyond { $tolerance_pct } %.
mp4-decl-frame-rate = Track { $track }: the stream declares a frame rate of { $declared } frames per second ({ $field } from the VUI or sequence header), the MP4 sample durations (timescale ÷ duration) give { $measured }.
mp4-decl-limit = Track { $track }: declared vs measured check limit reached { $kind ->
        [findings] ({ $limit } findings kept or pending); some of its differences between declared and measured are no longer reported.
        [edits] ({ $limit } edit list entries); its later entries are no longer compared with the samples.
        [durations] ({ $limit } distinct sample durations); its frame duration is no longer known, and neither its declared durations nor its edit list are judged any more.
       *[flags] ({ $limit } pending flag ranges); the sync flags of its later fragments are no longer compared with the stream.
    }

## MPEG-DASH MPD (ma-dash)

dash-encoding-unsupported = Unsupported MPD encoding (UTF-8, UTF-16 with BOM or ISO-8859-1 only).
dash-xml-malformed = Malformed XML: the MPD cannot be read.
dash-not-mpd = Not an MPD: the root is { $root }.
dash-doctype-refused = DOCTYPE refused: an MPD declares no DTD and no entity.
dash-too-large = MPD refused, limit exceeded: { $limit }.
dash-unknown-element = Unknown element kept without being read: { $element }.
dash-malformed-attribute = Malformed value: { $attribute } = { $value } ({ $reason ->
    [calendar] duration in years or months
    [entity] unknown entity
    [range] inverted byte range
    [overflow] byte range whose end exceeds 64 bits
    [missing] required attribute missing
    [unsafe_id] identifier unusable in a path, no segment
    [zero] zero value, no segment
    [too_long] URL longer than 16 KiB, ignored
   *[syntax] syntax
}).
dash-findings-capped = Message { $message } too frequent: { $omitted } further occurrence(s) not kept.
dash-check-budget = SegmentTimeline check budget exhausted ({ $limit } S entries): timeline of { $skipped } Representation(s) not checked.
dash-shown-uris-truncated = Shown Representation URIs beyond { $limit } bytes in total: { $truncated } URI(s) truncated.
dash-segment-info-conflict = Two segment addressing types at the same level ({ $level }): no segment.
dash-template-invalid = Invalid URL template: { $template }; no segment.
dash-segment-count-capped = More than { $limit } segments: list capped.
dash-baseurl-alternate = Alternate BaseURL not followed: { $url }.
dash-missing-attribute = Required attribute missing: { $attribute }.
dash-attribute-ignored = Unsupported attribute, ignored: { $attribute }. The computed segment count or numbers may be wrong.
dash-duplicate-id = Repeated identifier: { $element }@id = { $id }.
dash-no-segment-info = Representation without segment information or BaseURL: no segment.
dash-timeline-gap = Gap of { $ticks } units ({ $ms } ms) in the SegmentTimeline before segment { $segment }.
dash-timeline-overlap = Overlap of { $ticks } units ({ $ms } ms) in the SegmentTimeline before segment { $segment }.
dash-timeline-repeat-invalid = Invalid S@r repeat ({ $repeat }); the SegmentTimeline is not read further.
dash-timeline-outside-period = Segment { $segment } outside its Period ({ $where ->
    [before_offset] before presentationTimeOffset
   *[after_end] after the Period end
}).
dash-segment-too-long = Segment { $segment } longer than MPD@maxSegmentDuration.
dash-period-overlap = Period starting { $ms } ms before the end of the previous one.
dash-period-gap = Gap of { $ms } ms before this Period.
dash-period-sum-mismatch = Sum of Period durations ({ $sum_ms } ms) differs from mediaPresentationDuration ({ $total_ms } ms).
dash-period-empty = Period without AdaptationSet.
dash-profile-violation = Profile { $profile } not followed: { $rule ->
    [segment_base_index] SegmentBase with indexRange expected, one file per Representation
   *[segment_template] SegmentTemplate expected
}.
dash-profile-unknown = Unrecognised profile: { $profile }.
dash-namespace-legacy = Old MPD namespace accepted: { $namespace }.
dash-adaptationset-mixed = Heterogeneous AdaptationSet: { $what ->
    [content_type] different content types (ISO/IEC 23009-1)
    [container] different containers (ISO/IEC 23009-1)
   *[codec] different codec families (DASH-IF IOP)
}
dash-bandwidth-duplicate = Two Representations of the AdaptationSet declare the same bandwidth.
dash-xlink-unresolved = xlink link not followed: { $href }.
dash-live-mpd = Dynamic (live) MPD, never reloaded: availabilityStartTime { $availability_start ->
        [none] absent
       *[other] { $availability_start }
    }, minimumUpdatePeriod { $minimum_update_period ->
        [none] absent
       *[other] { $minimum_update_period } ms
    }, timeShiftBufferDepth { $time_shift_buffer_depth ->
        [none] absent
       *[other] { $time_shift_buffer_depth } ms
    }.
dash-protected = Protected content: { $scheme }{ $value ->
        [none] {""}
       *[other] {" "}({ $value })
    }, { $kid ->
        [none] no default_KID
       *[other] default_KID { $kid }
    }, { $systems ->
        [none] no DRM system declared
       *[other] systems { $systems }
    }.
dash-event-id-conflict = Two Events with identifier { $id } carry different data or times.
dash-event-after-period = Event at { $ms } ms, after the end of its Period.
dash-inband-unused = InbandEventStream { $scheme } declared, but no emsg of this scheme in the analyzed Representation.
dash-emsg-undeclared = { $count } emsg of scheme { $scheme } without an InbandEventStream of this scheme in the MPD (DASH-IF IOP)
dash-inband-not-checked = InbandEventStream declared for this MPEG-TS Representation, whose emsg are not read: consistency not checked.
dash-events-capped = More than { $max } Events in the MPD: the following ones are not recorded.
dash-segment-duration-deviation = Segment { $segment } of { $ms } ms, more than 50% away from the { $declared_ms } ms of @duration (DASH-IF IOP)
dash-representation-duration-mismatch = { $basis ->
    [end] Last described segment of the Representation ends at { $ms } ms, for a closed Period of { $period_ms } ms.
   *[total] Representation segments total { $ms } ms, for a Period of { $period_ms } ms.
}
dash-segment-count-mismatch = Video Representation with { $count } segments, against { $reference } for the first of the AdaptationSet, at equal duration.
dash-bitstream-switching-incompatible = bitstreamSwitching declared over different codec profiles: { $codecs }, incompatible initialisations (DASH-IF IOP)
dash-live-window = Live window computed at { $now }: segments { $first } to { $last }.
dash-live-window-empty = Live window computed at { $now }: { $reason ->
    [undated] availabilityStartTime missing, the window cannot be computed
   *[none] no segment available (Period not started yet, already out of the window, or machine clock off)
}.
dash-index-range-invalid = Unreadable sidx index (indexRange { $range ->
    [none] absent
   *[other] { $range }
}): { $reason ->
    [not_sidx] the range does not fall on a whole sidx box
    [not_found] no sidx box right after the initialization segment
    [timescale] nested sidx with another timescale, not supported
    [empty] sidx without any reference
    [too_deep] sidx nested beyond the { $limit } bound
    [too_large] { $limit } bound exceeded
    [too_many_segments] more segments than the { $limit } bound
   *[malformed] inconsistent references
}; no segment.
dash-sidx-empty-child = { $count } nested sidx without any reference: their duration has no segment.
dash-sidx-outside-period = { $count } sidx segment(s) outside Period { $period } (presentationTimeOffset and duration): not used in this Period.
dash-sidx-straddles-period = { $count } sidx segment(s) extend past a limit of Period { $period }: kept whole; their pictures may also be counted in a neighboring Period, if there is one.
dash-sidx-references-too-many = Opening the Representation requires examining { $count } sidx references across all Periods, beyond the limit of { $limit }: it is not opened.
dash-period-no-segment = No segment in Period { $period } for the analyzed Representation.
dash-index-unreachable = sidx index not read ({ $uri }): { $error ->
        [status] the server answered with HTTP status { $status }
        [timeout] timed out
        [certificate] certificate refused
        [protocol] invalid or incomplete response
        [too-large] file too large
        [cancelled] read cancelled
        [refused] address refused (a remote manifest does not designate local files)
        [not-copied] not in the local copy (nothing is requested from the server)
        [not-copied-pending] not received yet: the local copy was interrupted
        [not-copied-not-media] not in the local copy: the server gave a manifest instead of media
        [not-copied-unreadable] not in the local copy: the playlist received is unreadable
        [not-copied-place] not in the local copy: its file could not be written
        [not-copied-uncopiable] not in the local copy: its Representation cannot be copied
        [copy-altered] the file of the local copy is missing, unreadable or has changed
       *[unreachable] server unreachable
    }.
dash-rep-not-copied = Representation { $online ->
        [yes] read online: its segments are neither copied nor checked in the local copy
       *[no] not copied: none of its segments is in the local copy
    }.
dash-segment-empty = Segment { $segment } empty: the server answers, but without a single byte.
dash-init-unreadable = Initialization segment unreadable: the server answers, but these bytes are not the header of an MP4 (moov box missing or damaged).
dash-segment-unreachable = Segment { $segment } unreachable: { $error ->
        [status] the server answered with HTTP status { $status }
        [timeout] timed out
        [certificate] certificate refused
        [protocol] invalid or incomplete response
        [too-large] resource too large
        [cancelled] probe cancelled
        [refused] address refused (a remote manifest does not designate local files)
        [not-copied] not in the local copy (nothing is requested from the server)
        [not-copied-pending] not received yet: the local copy was interrupted
        [not-copied-not-media] not in the local copy: the server gave a manifest instead of media
        [not-copied-unreadable] not in the local copy: the playlist received is unreadable
        [not-copied-place] not in the local copy: its file could not be written
        [not-copied-uncopiable] not in the local copy: its Representation cannot be copied
        [copy-altered] the file of the local copy is missing, unreadable or has changed
       *[unreachable] server unreachable
    }.
dash-init-unreachable = Initialization segment unreachable: { $error ->
        [status] the server answered with HTTP status { $status }
        [timeout] timed out
        [certificate] certificate refused
        [protocol] invalid or incomplete response
        [too-large] resource too large
        [cancelled] probe cancelled
        [refused] address refused (a remote manifest does not designate local files)
        [not-copied] not in the local copy (nothing is requested from the server)
        [not-copied-pending] not received yet: the local copy was interrupted
        [not-copied-not-media] not in the local copy: the server gave a manifest instead of media
        [not-copied-unreadable] not in the local copy: the playlist received is unreadable
        [not-copied-place] not in the local copy: its file could not be written
        [not-copied-uncopiable] not in the local copy: its Representation cannot be copied
        [copy-altered] the file of the local copy is missing, unreadable or has changed
       *[unreachable] server unreachable
    }.
dash-bandwidth-exceeded = Declared bitrate too low (@bandwidth: { $declared } b/s): segment { $segment } would arrive too late with a @minBufferTime of { $buffer_ms } ms; at least { $needed } b/s would be needed.
dash-bandwidth-unchecked = @bandwidth not checked: { $reason ->
    [size] unknown size for { $count } segment(s), from segment { $segment } on; the computation starts again after each one
    [overflow] sizes or times out of the accepted values
   *[undeclared] @bandwidth, @minBufferTime or duration missing
}.
dash-bandwidth-measured = Measured average bitrate: { $measured } b/s{ $declared ->
    [0] {""}
   *[other] {" "}(@bandwidth: { $declared } b/s)
}.
dash-index-not-kept = Analyzer limit reached: the sidx index was read but is not kept (at most { $limit } bytes of indexes per session); it will be read again when the Representation is opened.
dash-reconstructed = Segments outside the MPD window, found by probing the server: { $before } before and { $after } after.
dash-reconstructed-cut = Representation table almost full (at most { $segments } segments and { $bytes } bytes of addresses): { $kept } segments outside the live window kept, the closest to it, and { $left_out } left out.
dash-reconstruct-not-template = Live stream in { $addressing }: only a SegmentTemplate makes it possible to look for segments outside the MPD window.
dash-reconstruct-variable-duration = The segment duration (S@d) changes within the SegmentTimeline: Time addresses outside the window cannot be computed, those segments are not looked for.
dash-reconstruct-no-pattern = The address template does not vary by a single Number or Time, or its values are out of range: segments outside the MPD window are not looked for.
dash-live-edge-missing = Segments missing from the server, or still empty, at the edge of the live window: { $before ->
    [0] none at the start
   *[other] { $before } at the start, from segment { $before_number } ({ $before_uri }), which the server may have removed since the time of the window
}; { $after ->
    [0] none at the end
   *[other] { $after } at the end, from segment { $after_number } ({ $after_uri }), possibly not published yet or machine clock ahead
}.
dash-control-capped = Analyzer limit reached: { $what ->
    [reconstruct] segments outside the live window not looked for, or only in part, for { $skipped } Representation(s) (budget of { $limit } probes for the whole MPD, which also counts the Periods walked through and long addresses)
    [reconstruct_side] { $limit } segments looked for on one side of the live window for { $skipped } Representation(s); the server may hold more
    [reconstruct_table] search for segments outside the live window stopped or not done for { $skipped } Representation(s), their table being full (at most { $limit } segments, those of the MPD first); the server may hold others
    [references] more than { $limit } sidx references to compare with the Periods; bitrate and durations not checked for { $skipped } Representation(s)
    [heads] segment heads not read for { $skipped } Representation(s) (more than { $limit } segments to read, index not kept, or server without partial reads); their alignment and access points are not checked
    [head_bytes] first picture not read within the first { $limit } bytes of at least one segment, for { $skipped } Representation(s); the access point of these segments, and their alignment if no timestamp was read, are not checked
    [inits] initialization segment of more than { $limit } bytes for { $skipped } Representation(s); declared values and protection not checked
   *[segments] more than { $limit } segments to probe; those of { $skipped } Representation(s) are not probed
}.
dash-segment-misaligned = Segment alignment fault: segment { $segment } starts { $offset_ms } ms away from that of base variant { $base }{ $declared ->
    [true] {" "}according to the declared times
   *[false] {""}
}{ $count ->
    [1] {""}
   *[other] {" "}({ $steady ->
        [false] offset of up to { $worst_ms } ms
       *[true] same offset
    } over { $count } consecutive segments)
}.
dash-segment-not-sap = Segment { $segment } starts with { $measured ->
    [0] a picture that is not an access point
   *[other] an access point of type { $measured }
}, although type { $declared } is announced{ $count ->
    [1] {""}
   *[other] {" "}({ $count } such segments)
}.
dash-codecs-mismatch = Declared @codecs “{ $declared }”, but the first segment shows { $codec }{ $profile ->
    [0] {""}
   *[other] {" "}(profile { $profile }, level { $level })
}.
dash-resolution-mismatch = Declared size { $declared }, but the first segment shows { $measured }.
dash-framerate-mismatch = Declared @frameRate { $declared }, but the first segment shows { $measured } frames per second.
dash-sar-mismatch = Declared @sar { $declared }, but the first segment shows { $measured }.
dash-mime-mismatch = Declared @mimeType { $declared }, but the first segment is { $measured ->
    [mp2t] MPEG-2 TS
    [mp4] MP4
   *[other] { $measured }
}.
dash-kid-mismatch = Declared default_KID { $declared }, but the initialization segment has { $measured }.
dash-protection-mismatch = { $declared ->
    [true] ContentProtection declared, but no track of the initialization segment is encrypted
   *[false] Encrypted track in the initialization segment, without any declared ContentProtection
}.
dash-period-no-match = No analyzable Representation of Period { $period } continues the one of the previous Period: analysis stops at the end of the latter.
dash-segment-uris-too-large = Segment addresses exceed { $limit } bytes in total: the Representation is not opened.
dash-element-misplaced = Element { $element } under { $parent }: a level where it is not read, ignored.
dash-essential-property = EssentialProperty declared: { $scheme }{ $value ->
        [none] {""}
       *[other] {" "}({ $value })
    }; a player that does not understand this scheme ignores the element carrying it.

# Video conformance (ma-conform)
vid-pass-au-skipped = Video check: { $count ->
    [one] { $count } picture was not fully checked because it is unreadable or too large (picture { $first }, decoding order, from 0)
   *[other] { $count } pictures were not fully checked because they are unreadable or too large (the first one: picture { $first }, decoding order, from 0)
}.
vid-pass-before-access = Video check: { $count ->
    [one] { $count } picture was not judged (picture { $first }, decoding order, from 0)
   *[other] { $count } pictures were not judged (the first one: picture { $first }, decoding order, from 0)
}. { $access ->
    [none] Parameters (SPS, PPS) are missing, and no access point was read in the file: the video cannot be judged. If the stream contains one, a longer capture will allow it to be judged
    [before_pmt] Parameters (SPS, PPS) are missing before the first access point read: the video starts before the table (PMT) that declares it, and what comes before that table was not read
    [lost] Parameters (SPS, PPS) are missing before the first access point read: packets were lost since the start of the file, and may have carried them
   *[later] Before the first access point, parameters (SPS, PPS) are missing: this is normal for a capture taken while on air
}.
vid-pass-au-cut = Video check: { $count ->
    [one] { $count } picture contains more than { $limit } units (picture { $first }, decoding order, from 0). Only the first { $limit } were checked
   *[other] { $count } pictures contain more than { $limit } units (the first one: picture { $first }, decoding order, from 0). Only the first { $limit } of each were checked
}.
vid-pass-sequences-cut = Video check: the video parameters change at least { $limit } times. Pictures from picture { $first } (decoding order, from 0) onwards were not checked.
vid-pass-encrypted = Video check: track { $track } is encrypted. Its pictures are neither read nor checked.
vid-pass-segments-unreachable = Video check incomplete: { $count ->
    [one] { $count } picture (picture { $first }, decoding order, from 0) was not checked
   *[other] { $count } pictures (the first one: picture { $first }, decoding order, from 0) were not checked
} because { $segments ->
    [one] segment { $number } can no longer be read
   *[other] { $segments } segments can no longer be read (the first one: segment { $number })
}: { $error ->
    [status] the server answered with HTTP status { $status }
    [timeout] timed out
    [protocol] invalid or incomplete response
    [too-large] segment too large
    [not-copied] not in the local copy
    [not-copied-pending] not received yet: the local copy was interrupted
    [not-copied-not-media] not in the local copy: the server gave a manifest instead of media
    [not-copied-unreadable] not in the local copy: the playlist received is unreadable
    [not-copied-place] not in the local copy: its file could not be written
    [not-copied-uncopiable] not in the local copy: its Representation cannot be copied
    [copy-altered] the file of the local copy is missing, unreadable or has changed
   *[unreachable] server unreachable
}.{ $advice ->
    [server] {" "}Run the check again when the server responds.
    [complete] {" "}Complete the copy, then run the check again.
    [remake] {" "}Start the same copy again to repair it, then run the check again.
   *[none] {""}
}
vid-order-aud = { $reason ->
    [repeat] Second AUD in the same access unit (unit no. { $rank })
    [inside] AUD (unit no. { $rank }) followed by a slice that is not the first of its picture: either the AUD splits this picture in two, or the start of the picture is missing
   *[late] AUD in position { $rank } of the access unit: { $unit } comes before it
}. An access unit has only one AUD, in first position ({ $clause }).
vid-order-incomplete-au = The first slice of the picture has first_mb_in_slice = { $first_mb } instead of 0: { $unit ->
    [none] the start of the picture is missing from the stream
   *[other] either the { $unit } unit placed before it splits a picture in two, or the start of the picture is missing
} ({ $clause }).
vid-order-param-unavailable = The slice (unit no. { $rank }, { $unit }) depends on { $set } { $id }, which no readable unit carried before it: the picture cannot be decoded ({ $clause }).
vid-order-buffering-period = buffering_period SEI found as message no. { $message } of SEI unit no. { $sei } in the access unit: it must be the first message of the first SEI unit ({ $clause }).
vid-order-prefix-late = Unit { $unit } (no. { $rank }) after the last slice of the picture: it must come before it, or open the next access unit ({ $clause }).
vid-order-suffix-early = Unit { $unit } (no. { $rank }) before the first slice of the picture: it must follow it ({ $clause }).
vid-order-end = Unit { $unit } (no. { $rank }) after { $end ->
    [stream] the end of stream unit, which must be the last one of the access unit
   *[sequence] the end of sequence unit, which must follow the whole picture
} ({ $clause }).
vid-order-mpeg2-extension = { $missing ->
    [sequence_extension] The sequence header
   *[picture_coding_extension] The picture header
} is not followed by { $missing }, mandatory right after it in MPEG-2: unit no. { $rank } is { $unit } ({ $clause }).
vid-order-mpeg2-sequence = { $reason ->
    [gop_first] GOP header placed before the sequence header of the same picture: it must follow it
    [after_end] Picture after sequence_end_code, without a new sequence header: the stream has ended at that point
    [b_picture] The first picture after a sequence header is a B picture: it must be an I or P picture
   *[second_field] Sequence header repeated between the two fields of the same picture
} ({ $clause }).
vid-profile-tool = { $profile } profile: { $tool ->
    [cabac] CABAC entropy coding is forbidden: only CAVLC is allowed
    [transform_8x8] 8 × 8 transform enabled, forbidden
    [b_slices] B slices, forbidden
    [sp_si_slices] SP or SI slices, forbidden
    [data_partitioning] data-partitioned slices (NAL 2 to 4), forbidden
    [interlace] interlaced coding allowed by the SPS (frame_mbs_only_flag = 0), forbidden
    [chroma] { $value } chroma, beyond { $limit }
    [monochrome] monochrome picture (4:0:0), whereas only 4:2:0 is allowed
    [bit_depth] { $value } bits per sample, beyond { $limit }
    [slice_groups] { $value } slice groups, beyond { $limit }
    [redundant_pictures] redundant pictures announced by the PPS (redundant_pic_cnt_present_flag = 1), forbidden
    [weighted_prediction] weighted prediction, forbidden
    [reference_frames] { $value } reference frames declared, whereas every picture must be an IDR without reference
    [reordering] reordering of { $value } frames declared, whereas every picture must be an IDR
    [dpb_size] decoded picture buffer size of { $value }, beyond { $limit }
    [non_idr_pictures] non-IDR picture, whereas all of them must be IDR (Intra profile)
    [non_irap_pictures] non-IRAP picture, whereas all of them must be IRAP (Intra profile)
    [separate_planes] separately coded colour planes (separate_colour_plane_flag = 1), forbidden
    [several_pictures] more than one picture, whereas the stream must contain only one
    [tiles_and_wavefronts] tiles and wavefront processing (WPP) enabled together, a forbidden combination
    [tile_width] tile column { $value } samples wide, below the minimum of { $limit }
    [tile_height] tile row { $value } samples high, below the minimum of { $limit }
    [chroma_qp_offset_list] chroma QP offset list (chroma_qp_offset_list_enabled_flag = 1), forbidden
    [field_pictures] separately coded fields (field_seq_flag = 1)
    [b_pictures] B pictures, forbidden
    [intra_dc_precision] intra DC coefficient precision of { $value } bits, beyond { $limit }
    [frame_rate_extension] frame_rate_extension_n/d = { $value }, whereas both fields must be 0
    [aspect_ratio] 2.21:1 display aspect ratio (aspect_ratio_information = 4), which no profile allows
    [repeat_first_field] repeat_first_field = 1, forbidden at this frame rate
    [scalable_extension] scalable extension, forbidden
   *[other] forbidden tool { $tool }
} ({ $clause }).
vid-profile-constraint = { $tool ->
    [flag_one] { $flag } is 1, while level { $claim } requires 0: the High tier only exists from level 4
    [flag_zero] { $flag } is 0, whereas the { $claim } profile requires it to be 1
   *[other] { $flag } = 1 announces { $claim ->
        [frames] a stream without separately coded fields
        [no_b] a stream without B slices
       *[other] conformance to the { $claim } profile
    }, which the stream contradicts: { $tool ->
        [high_syntax] chroma_format_idc is in the SPS, as in every High profile, which the { $claim } profile forbids
        [cabac] CABAC entropy coding is forbidden: only CAVLC is allowed
        [transform_8x8] 8 × 8 transform enabled, forbidden
        [b_slices] B slices, forbidden
        [sp_si_slices] SP or SI slices, forbidden
        [data_partitioning] data-partitioned slices (NAL 2 to 4), forbidden
        [interlace] interlaced coding allowed by the SPS (frame_mbs_only_flag = 0), forbidden
        [chroma] { $value } chroma, beyond { $limit }
        [monochrome] monochrome picture (4:0:0), whereas only 4:2:0 is allowed
        [bit_depth] { $value } bits per sample, beyond { $limit }
        [slice_groups] { $value } slice groups, beyond { $limit }
        [redundant_pictures] redundant pictures announced by the PPS (redundant_pic_cnt_present_flag = 1), forbidden
        [weighted_prediction] weighted prediction, forbidden
        [reference_frames] { $value } reference frames declared, whereas every picture must be an IDR without reference
        [reordering] reordering of { $value } frames declared, whereas every picture must be an IDR
        [dpb_size] decoded picture buffer size of { $value }, beyond { $limit }
        [non_idr_pictures] non-IDR picture, whereas all of them must be IDR (Intra profile)
        [non_irap_pictures] non-IRAP picture, whereas all of them must be IRAP (Intra profile)
        [separate_planes] separately coded colour planes (separate_colour_plane_flag = 1), forbidden
        [several_pictures] more than one picture, whereas the stream must contain only one
        [tiles_and_wavefronts] tiles and wavefront processing (WPP) enabled together, a forbidden combination
        [tile_width] tile column { $value } samples wide, below the minimum of { $limit }
        [tile_height] tile row { $value } samples high, below the minimum of { $limit }
        [chroma_qp_offset_list] chroma QP offset list (chroma_qp_offset_list_enabled_flag = 1), forbidden
        [field_pictures] separately coded fields (field_seq_flag = 1)
       *[other] forbidden tool { $tool }
    }
} ({ $clause }).
vid-profile-unjudged = { $reason ->
    [scope] { $profile } profile: not supported by the conformance check. The tools and limits of this profile are not verified
    [combination] { $profile } profile: the constraint flags of the SPS designate no profile of H.265 table A.2. No tool or limit can be verified
    [space] { $profile }: reserved value, which makes the declared profile impossible to interpret. No tool or limit is verified
    [level] Level 8.5 declared ({ $profile } profile): the standard sets no limit there. Size, bit rate and buffer are not verified
    [dvb] { $profile }: broadcast format that the DVB check does not cover yet. Size, rate, level and colour are not verified for DVB
    [mpeg1] MPEG-1 stream (no sequence_extension): without an MPEG-2 profile or level, its conformance is not verified
    [level_unknown] { $profile }: the standard does not define this level for this profile. Size, rate, bit rate and buffer are not verified
   *[unknown] { $profile }: reserved or unknown value. No tool or limit is verified
}.
vid-level-size = Level { $level }: { $size ->
    [declared] declared
   *[coded] coded
} picture size of { $width } × { $height }, { $what ->
    [width] width beyond { $limit }
    [height] height beyond { $limit }
    [height_not_25] height beyond { $limit } lines, allowed at 25 frames/s only
    [macroblocks] that is { $value } macroblocks, beyond { $limit }
   *[samples] that is { $value } luma samples, beyond { $limit }
} ({ $clause }).
vid-level-rate = Level { $level }: { $source ->
    [measured] rate of { $rate }.{ $frac } pictures/s, measured on decoding times
   *[declared] declared rate of { $rate } pictures/s
}, { $what ->
    [frame_rate] beyond { $limit } pictures/s
    [macroblocks] that is { $value } macroblocks/s at this picture size, beyond { $limit }
   *[samples] that is { $value } luma samples/s at this picture size, beyond { $limit }
} ({ $clause }).
vid-level-dpb = Level { $level }: { $field ->
    [max_num_ref_frames] { $value } declared reference frames ({ $field })
    [sps_max_dec_pic_buffering_minus1] decoded picture buffer (DPB) of { $value } pictures, declared by { $field } + 1
   *[max_dec_frame_buffering] decoded picture buffer (DPB) of { $value } frames, declared by { $field }
}, beyond { $limit } at this picture size ({ $clause }).
vid-level-hrd-rate = Declared bit rate ({ $hrd ->
    [VBV] bit_rate
   *[other] { $hrd } HRD
}) of { $value } bit/s, beyond { $limit } bit/s, the { $hrd ->
    [VBV] maximum
   *[other] { $hrd } maximum
} of level { $level }{ $tier ->
    [none] { "" }
   *[other] , { $tier } tier,
}{ $hrd ->
    [VBV] { "" }
   *[other] { " " }in { $profile } profile
} ({ $clause }).
vid-level-hrd-cpb = Declared buffer size ({ $hrd ->
    [VBV] VBV
   *[other] CPB, { $hrd } HRD
}) of { $value } bits, beyond { $limit } bits, the { $hrd ->
    [VBV] maximum
   *[other] { $hrd } maximum
} of level { $level }{ $tier ->
    [none] { "" }
   *[other] , { $tier } tier,
}{ $hrd ->
    [VBV] { "" }
   *[other] { " " }in { $profile } profile
} ({ $clause }).
vid-level-mv = The SPS announces vertical motion vectors up to { $value } samples (log2_max_mv_length_vertical), while level { $level } limits them to { $limit }. This is only an upper bound: the stream still conforms if its actual vectors, not measured here, fit the level ({ $clause }).
vid-level-coding = Level { $level }: { $field ->
    [direct_8x8_inference_flag] direct_8x8_inference_flag is 0, while this level requires 1: direct mode must take its vectors per 8 × 8 block
   *[frame_mbs_only_flag] interlaced coding allowed by the SPS (frame_mbs_only_flag is 0), while this level only allows whole frames
} ({ $clause }).
vid-level-tiles = Level { $level }: { $value } tile { $what ->
    [rows] rows
   *[columns] columns
}, beyond { $limit } ({ $clause }).
vid-level-slices = Level { $level }: { $value } slice segments in the picture, beyond { $limit } ({ $clause }).
vid-level-ctb = Level { $level }: CTBs of { $value } × { $value }, while only 32 × 32 and 64 × 64 are allowed from level 5 ({ $clause }).
vid-level-measured-rate = Measured bit rate of { $value } bit/s over one second, all units included, beyond { $limit } bit/s, the { $hrd ->
    [VBV] maximum
   *[other] { $hrd } maximum
} of level { $level }{ $tier ->
    [none] { "" }
   *[other] , { $tier } tier,
}{ $hrd ->
    [VBV] { "" }
   *[other] { " " }in { $profile } profile
}. That second ends { $clock ->
    [rate] { $ms } ms after the start of the sequence, from the declared rate (stream without timestamps)
   *[dts] at DTS { $ms } ms
}. This is a measurement, not the declared bit rate: the decoder buffer can absorb a peak, which alone does not prove a deviation from the standard ({ $clause }).
vid-output-idr-poc = IDR picture with POC { $poc }: the POC of an IDR picture must be 0, as the display order starts again from it ({ $clause }).
vid-output-duplicate-poc = POC { $poc } is already used by picture { $other } (decoding order, starting from 0) of the same sequence: the display order of the two pictures is undetermined ({ $clause }).
vid-output-reorder = { $value ->
    [1] 1 picture decoded before this one is
   *[other] { $value } pictures decoded before this one are
} displayed after it, whereas { $field } announces at most { $limit }: a decoder that relies on it may display pictures out of order ({ $clause }).
vid-output-pts-order = The PTS order contradicts the display order of the video stream: this picture has POC { $poc } and PTS { $pts }, picture { $other } (decoding order, starting from 0) has POC { $other_poc } and PTS { $other_pts } (PTS in 90 kHz units). The lowest POC must be displayed first ({ $clause }).
vid-output-mpeg2-temporal-reference = temporal_reference = { $value } instead of { $expected }: { $after ->
    [gop] the first picture displayed after a GOP header must carry 0
   *[picture] it must increase by 1 from the picture displayed just before, picture { $other } (decoding order, starting from 0). A picture is missing, extra or misnumbered
} ({ $clause }).
vid-hdr-fall-over-cll = MaxFALL ({ $fall } cd/m²) exceeds MaxCLL ({ $cll } cd/m²): the average light level of a picture cannot exceed that of its brightest pixel. These two announced maximums contradict each other, or are swapped ({ $clause }).
vid-hdr-primaries = { $transfer } transfer { $primaries ->
    [none] without declared primaries
    [2] with unspecified primaries (colour_primaries = 2)
   *[other] with primaries other than BT.2020 (colour_primaries = { $primaries })
}: { $clause } defines { $transfer } only with BT.2020 primaries (colour_primaries = 9). A display may show wrong colours.
vid-hdr-10plus-without-pq = HDR10+ metadata ({ $clause }) in a stream { $transfer ->
    [none] whose transfer is not declared
    [2] whose transfer is unspecified (transfer_characteristics = 2)
   *[other] not declared as PQ (transfer_characteristics = { $transfer })
}: HDR10+ is used with the PQ transfer (transfer_characteristics = 16). A player may ignore this metadata.
vid-hdr-dovi-signalling = { $reason ->
    [no_rpu] Dolby Vision declared by the container (profile { $profile }, with dynamic metadata), but no picture read in the sequence carries that metadata (RPU, NAL unit { $nal })
   *[unsignalled] NAL unit { $nal } in the stream, usually reserved for Dolby Vision, but { $container ->
        [ts] no Dolby Vision descriptor was recognised in the PMT
       *[mp4] the track has no Dolby Vision configuration (dvcC or dvvC box)
    }: if it really is Dolby Vision, a player will not know
}.
vid-hdr-cll-over-mastering = MaxCLL ({ $cll } cd/m²) exceeds the maximum luminance of the mastering display ({ $luminance } cd/m²): this is allowed, but some pixels are brighter than what that display could show during grading ({ $clause }).
vid-hdr-pq-without-metadata = PQ video without static HDR metadata: { $reason ->
    [zero] neither mastering display nor light level (the values present all mean "not indicated")
   *[absent] neither mastering display nor content light levels
}. This is allowed: the display adapts the picture without knowing how bright the content is ({ $clause }).
vid-sys-aud = Picture without an access unit delimiter (AUD): in a TS, each access unit must begin with its own. Without it, a decoder or a multiplexer may split the pictures wrongly ({ $clause }).
vid-sys-descriptor = Video descriptor of the PMT, { $field ->
    [profile_idc] profile { $declared } announced, but the video uses profile { $found }, which it does not include
    [level_idc] level { $declared } announced, but the video requires level { $found }
    [tier_flag] { $declared } tier announced, but the video uses the { $found } tier
    [source_scan] { $declared } scan announced, but the SPS declares { $found } scan
    [frame_only_constraint_flag] frame_only_constraint_flag = 1 (whole frames only), but each coded picture is a field
    [HDR_WCG_idc] HDR_WCG_idc = { $declared } (no HDR), but the video is { $found }
   *[other] { $field } = { $declared }, but the video declares { $found }
}. A receiver that relies on the PMT may accept a video it cannot decode, or display it wrongly ({ $clause }).
vid-dvb-rap-interval = { $reason ->
    [between] { $ms } ms between two access points (since picture { $other }, decoding order, from 0)
    [start] { $ms } ms before the first access point (since picture { $other }, decoding order, from 0)
    [end] { $ms } ms without a new access point (since picture { $other }, decoding order, from 0)
   *[none] No access point in { $ms } ms (since picture { $other }, decoding order, from 0)
}: DVB requires one at least every { $limit } ms. A receiver that changes channel waits that long for its first picture ({ $clause }, { $edition }).
vid-dvb-rap-mean = Access points { $ms } ms apart on average (over { $intervals } intervals): DVB recommends { $limit } ms at most, for fast channel changes ({ $clause }, { $edition }).
vid-dvb-mpeg2-rap = { $reason ->
    [between] { $ms } ms between two sequence headers followed by an I picture (since picture { $other }, decoding order, from 0)
    [start] { $ms } ms before the first sequence header followed by an I picture (since picture { $other }, decoding order, from 0)
    [end] { $ms } ms without a new sequence header followed by an I picture (since picture { $other }, decoding order, from 0)
   *[none] No sequence header followed by an I picture in { $ms } ms (since picture { $other }, decoding order, from 0)
}: DVB recommends one at least every { $limit } ms, for fast channel changes ({ $clause }, { $edition }).
vid-dvb-rap-indicator = Access point whose TS packet has random_access_indicator = 0: DVB { $codec ->
    [mpeg2] recommends
   *[other] requires
} the value 1. A receiver or a multiplexer that relies on it does not see this point ({ $clause }, { $edition }).
vid-dvb-rap-params = The TS announces an access point (random_access_indicator = 1), but the { $missing } is missing before the picture: a receiver that starts here cannot decode it ({ $clause }, { $edition }).
vid-dvb-format = Format outside the DVB broadcast profiles, the closest being { $nearest }: { $field ->
    [profile] profile { $found }, allowed: { $expected }
    [constraints] { $found }, expected: { $expected }
    [level] level { $found }, allowed: { $expected }
    [tier] { $found } tier, expected: { $expected }
    [bit_depth] { $found } bits per sample, allowed: { $expected }
    [size] size { $found }, allowed full-screen: { $expected }. Another size is only allowed for a picture displayed smaller than the screen, which the stream does not say
    [size_max] size { $found }, beyond the allowed maximum: { $expected }
    [frame_rate] { $found ->
        [none] frame rate not declared, allowed: { $expected }
       *[other] { $found } frames per second, allowed: { $expected }
    }
    [fixed_frame_rate_flag] fixed_frame_rate_flag = { $found }, expected: { $expected } (fixed frame rate)
    [aspect] { $found ->
        [none] picture or sample aspect ratio not declared, allowed: { $expected }
       *[other] picture or sample aspect ratio { $found }, allowed: { $expected }
    }
   *[scan] interlaced scan, only allowed in HEVC with 1080 lines, without HDR
} ({ $clause }, { $edition }).
vid-dvb-colour = { $reason ->
    [absent] Colour not described in the stream: DVB requires it to be signalled for this format ({ $nearest }). The receiver has to guess, and may show wrong colours
   *[value] { $field } = { $found }, expected: { $expected } for { $nearest }. A DVB receiver may show wrong colours
} ({ $clause }, { $edition }).
vid-dvb-range = Full-range HEVC video (video_full_range_flag = 1): DVB requires limited range. A receiver that expects it crushes blacks and whites ({ $clause }, { $edition }).
vid-dvb-hlg-sei = HLG access point (transfer_characteristics = 14) without the alternative_transfer_characteristics SEI: DVB requires it at every access point. A receiver that starts here displays the video as SDR ({ $clause }, { $edition }).
vid-dvb-chroma-loc = { $reason ->
    [absent] Chroma location not declared: DVB { $codec ->
        [hevc] requires
       *[h264] recommends
    } signalling it{ $advised ->
        [none] {""}
       *[other] {" "}(type { $advised } advised)
    }
   *[type] Chroma location of type { $top } (top field) and { $bottom } (bottom field): DVB recommends type { $advised }
}. The receiver may shift colours slightly ({ $clause }, { $edition }).

# Video timing and buffers (ma-timing); `-hint`: suggested fix
tim-margin-low = { $side ->
    [late] Picture arrived too late: the last byte of picture { $picture } (decoding order, from 0) arrives { $worst }.{ $frac } ms after its decoding instant (DTS, or PTS if the DTS is absent), for a wanted margin of { $threshold } ms{ $count ->
        [1] {""}
       *[other] {" "}({ $count } pictures under this threshold in { $duration } ms)
    }. The picture may be skipped or frozen.
   *[early] Low margin before decoding: { $worst }.{ $frac } ms at its lowest, at picture { $picture } (decoding order, from 0), for a threshold of { $threshold } ms{ $count ->
        [1] {""}
       *[other] {" "}({ $count } pictures in { $duration } ms)
    }. No standard sets this threshold, but if the margin keeps falling, pictures will reach the decoder too late.
}
tim-margin-low-hint = The multiplexer delay may be too short, or its bitrate too tight for this video. If the margin falls slowly, the encoder clock might not follow the multiplexer clock.
tim-pts-before-dts = PTS lower than DTS: picture { $picture } (decoding order, from 0) should be displayed { $worst }.{ $frac } ms before it is decoded{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. The decoder cannot display it in time ({ $clause }).
tim-pts-before-dts-hint = The offset between DTS and PTS may be too small for the B pictures of the stream. It might have to be increased in the encoder or the multiplexer.
tim-dts-not-increasing = DTS not increasing: at picture { $picture } (decoding order, from 0), the decoding time (DTS, or PTS without a DTS) { $change ->
    [same] is the same as that of the previous timed picture
   *[back] goes back by { $worst }.{ $frac } ms from the previous timed picture
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. The decoder may skip pictures or resynchronise ({ $clause }).
tim-dts-not-increasing-hint = A splice or an encoder restart may not be signalled as a discontinuity. If the stream has B pictures and no DTS at all, the multiplexer should probably write the DTS.
tim-dts-without-pts = DTS announced without a PTS on picture { $picture } (decoding order, from 0): PTS_DTS_flags = 01, a forbidden value{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. The decoder may not know when to display the picture ({ $clause }).
tim-dts-without-pts-hint = The multiplexer may not have received the PTS of the picture, or the PES header might have been damaged before multiplexing.
tim-dts-redundant = DTS present on picture { $picture } (decoding order, from 0) although it equals the PTS{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. It shall only be written when it differs ({ $clause }).
tim-dts-redundant-hint = The multiplexer may always write both timestamps. A setting might be enough to write only the PTS when they are equal. Playback should not suffer.
tim-pts-missing = PTS missing { $place ->
    [start] on the first picture of the video
   *[break] on the first picture after a decoding discontinuity
}, where it is mandatory. The decoder may not know when to display it ({ $clause }).
tim-pts-missing-hint = If the file is an extract or an edit, the cut may have been made between two timed pictures. Otherwise, the multiplexer might not time the picture that follows a splice.
tim-cadence-drift = Frame rate drift: picture { $picture } (decoding order, from 0) is displayed { $worst }.{ $frac } ms too { $side ->
    [late] late
   *[early] early
} compared with the reference frame rate, counted from the start of the section (threshold: { $threshold } ms){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}.
tim-cadence-drift-hint = Pictures may have been repeated or lost before encoding, or the source clock might differ slightly from the announced frame rate. An undeclared variable frame rate would have the same effect.
tim-cadence-step = PTS jump: picture { $picture } (decoding order, from 0) is displayed { $worst }.{ $frac } ms { $side ->
    [late] later
   *[early] earlier
} than the frame rate implies after the picture displayed just before{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}.
tim-cadence-step-hint = A picture may have been repeated or lost here, during capture, encoding or editing. A frame rate change would have the same effect.
tim-av-drift = Gap between audio and video: at picture { $picture } (decoding order, from 0), the audio is { $worst }.{ $frac } ms { $side ->
    [late] behind
   *[early] ahead of
} the video since the start of the section (threshold: { $threshold } ms){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. Each track is compared with its theoretical duration: this does not prove an audible offset.
tim-av-drift-hint = Audio and video may not follow the same clock, or pictures or audio frames might be missing. Listening near the end of the file might confirm it.
buf-late = Picture received too late: the last byte of picture { $picture } (decoding order, from 0) arrives { $worst }.{ $frac } ms after its decoding time (DTS, or PTS without a DTS){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. The decoder buffer (EB) does not hold the whole picture in time: it may be skipped or frozen ({ $clause }).
buf-late-hint = The multiplexer delay may be too short, or the transport bitrate too low during a video bitrate peak. Increasing either, or reducing the peaks at encoding, might be enough. If the lateness starts at a clock (PCR) jump, even an announced one, the timestamps (PTS and DTS) may not have followed it: set them again on the new clock.
buf-tb-overflow = Transport buffer (TB) overflow: { $worst } bytes for { $size }, at picture { $picture } (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. The receiver may lose video packets ({ $clause }).
buf-tb-overflow-hint = The video packets may be sent in bursts. The multiplexer could spread them more evenly.
buf-mb-overflow = Multiplexing buffer (MB) overflow: { $worst } bytes for { $size }, at picture { $picture } (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. The receiver may lose video data ({ $clause }).
buf-mb-overflow-hint = The video may arrive too early: when the next buffer (EB) is full, data pile up here. Reducing the multiplexer delay or smoothing the output might be enough. If the transport buffer (TB) overflows on the same pictures, the cause is probably the same: pictures sent in one block.
buf-eb-overflow = Video buffer (EB) overflow: { $worst } bytes for { $size }, before picture { $picture } (decoding order, from 0) is decoded{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. The decoder may lose data ({ $clause }).
buf-eb-overflow-hint = The delays declared in the video (HRD or vbv_delay) may not match the DTS, or the encoder might exceed the buffer size it declares.
buf-eb-underflow = Picture incomplete when decoded: the last byte of picture { $picture } (decoding order, from 0) is received in time, but enters the video buffer (EB) { $worst }.{ $frac } ms after the decoding time{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. The picture may be skipped or frozen ({ $clause }).
buf-eb-underflow-hint = The picture may arrive just too late, still held in the previous buffers: a slightly longer multiplexer delay, or lower bitrate peaks at encoding, might be enough. If the stream declares its delays (HRD or vbv_delay), they may end after the DTS: the encoder would then be the one to correct.
buf-mb-underflow = Data missing from the multiplexing buffer (MB): a byte of picture { $picture } (decoding order, from 0) arrives there { $worst }.{ $frac } ms after the time at which the stream declares that it leaves{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A decoder that follows the declared delays may run out of data ({ $clause }).
buf-mb-underflow-hint = The multiplexer may not send the video according to the delays it declares (HRD or vbv_delay). If it does not follow them, it should probably announce the leak method in the descriptor.
buf-tb-not-empty = Transport buffer (TB) never empty for { $worst }.{ $frac } ms, up to picture { $picture } (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. It shall empty at least once every second ({ $clause }).
buf-tb-not-empty-hint = The video bitrate in the transport may exceed for a long time what the declared bitrate (HRD) or the level allows. Lowering it, or declaring a higher bitrate or level, might be enough.
buf-mb-not-empty = Multiplexing buffer (MB) never empty for { $worst }.{ $frac } ms, up to picture { $picture } (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. It shall empty at least once every second ({ $clause }).
buf-mb-not-empty-hint = The video may arrive too early, and the next buffer (EB) stays full. Reducing the multiplexer delay might be enough.
buf-delay = Too long in the buffers: the first byte of picture { $picture } (decoding order, from 0) arrives { $worst }.{ $frac } ms before its decoding, for { $limit } s at most{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A receiver may run out of memory ({ $clause }).
buf-delay-hint = The multiplexer delay may be too long, or the video bitrate very low for the buffer size used. Reducing this delay might be enough.
buf-au-too-large = Picture larger than the video buffer (EB): { $worst } bytes for { $size }, at picture { $picture } (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. It cannot fit there whole when decoded ({ $clause }).
buf-au-too-large-hint = The encoder may not limit the size of pictures, or the declared buffer size or level might be too small for this stream.
buf-cpb-overflow = CPB overflow (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }): { $worst } bits for a declared size of { $size }, just before the removal of picture { $picture } (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A decoder sized for this stream may lose data ({ $clause }).
buf-cpb-overflow-hint = The HRD size or bit rate may be wrongly declared, or the rate control of the encoder might not take it into account. Remultiplexing that removes filler data would also give this kind of deviation.
buf-cpb-underflow = CPB underflow (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }): at picture { $picture } (decoding order, from 0), the last bit arrives { $worst }.{ $frac } ms after the declared removal time{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A decoder that follows these times does not have the whole picture yet ({ $clause }).
buf-cpb-underflow-hint = The picture may be too large for the declared bit rate, or the SEI delays might no longer match the stream. If pictures may be late by design (low delay), low_delay_hrd_flag should probably be 1.
buf-cpb-initial-delay = Inconsistent initial CPB delay (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }): at picture { $picture } (decoding order, from 0), initial_cpb_removal_delay is { $worst }.{ $frac } ms too { $side ->
    [short] short
   *[long] long
} for what the stream has already transmitted{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A decoder that starts there does not get the same times as one that has read from the beginning ({ $clause }).
buf-cpb-initial-delay-hint = Data may have been added or removed after encoding without computing the SEI again, or the actual bit rate might differ from the declared one. At constant bit rate, checking the filler data might help.
buf-cpb-initial-range = Initial CPB delay out of range (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }): at picture { $picture } (decoding order, from 0), initial_cpb_removal_delay { $kind ->
    [zero] is zero, which is forbidden
   *[long] is { $worst }.{ $frac } ms, more than the { $max }.{ $max_frac } ms that the CPB holds at the declared bit rate
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
} ({ $clause }).
buf-cpb-initial-range-hint = The declared CPB size may be too small, or the delay might have been computed for another bit rate.
buf-cpb-initial-alt-range = Alternative initial CPB delay out of range (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }): at picture { $picture } (decoding order, from 0), initial_alt_cpb_removal_delay { $kind ->
    [zero] is zero, which is forbidden
   *[long] is { $worst }.{ $frac } ms, more than the { $max }.{ $max_frac } ms that the CPB holds at the declared bit rate
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
} ({ $clause }).
buf-cpb-initial-alt-range-hint = The declared CPB size may be too small, or the delay might have been computed for another bit rate.
tim-hrd-dts = DTS in disagreement with the HRD: at picture { $picture } (decoding order, from 0), the DTS is { $found }.{ $found_frac } s, whereas the SEI give { $expected }.{ $expected_frac } s, which is { $worst }.{ $frac } ms too { $side ->
    [early] early
   *[late] late
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. Depending on the clock it follows, a decoder does not decode this picture at the same time ({ $clause }).
tim-hrd-dts-hint = The multiplexer may have computed the DTS again without regard to the SEI, or pictures might have been removed or duplicated after encoding.
tim-hrd-pts = PTS in disagreement with the HRD: at picture { $picture } (decoding order, from 0), the PTS is { $found }.{ $found_frac } s, whereas the SEI give { $expected }.{ $expected_frac } s, which is { $worst }.{ $frac } ms too { $side ->
    [early] early
   *[late] late
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. Depending on the clock it follows, a decoder does not display this picture at the same time ({ $clause }).
tim-hrd-pts-hint = The output delay of this picture (dpb_output_delay) may be wrong in its SEI, or the multiplexer might have changed its PTS.
tim-hrd-output = Irregular output according to the HRD: the frame rate is declared fixed, but picture { $picture } (decoding order, from 0) is output { $worst }.{ $frac } ms too { $side ->
    [early] early
   *[late] late
} after the previous one{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A decoder that follows these times may judder ({ $clause }).
tim-hrd-output-hint = The output delay of a picture (dpb_output_delay) may be wrong, or a picture might have been removed after encoding. If the frame rate really varies, it should probably not be declared fixed.
buf-estimated-underflow = Estimated buffer empty too soon: at picture { $picture } (decoding order, from 0), the last bit would arrive { $worst }.{ $frac } ms after decoding{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. Estimate with a bit rate of { $rate } bit/s and a buffer of { $size } bits, { $source ->
    [declared] declared by the stream
   *[level] default values of the level, as the stream does not declare a NAL HRD
}.
buf-estimated-underflow-hint = This is not an error: the actual input bit rate is not known. A picture or a scene may be too large for delivery at this bit rate.
buf-no-hrd = Declared CPB not applicable: the stream does not declare a HRD. This is not an error.
buf-no-hrd-hint = For delivery at a constant or controlled bit rate, enabling the HRD in the encoder (for example nal-hrd with x264) might allow this check.
buf-hrd-no-sei = Declared CPB not simulated: the stream declares a HRD, but at least one of the two SEI that give its times, buffering_period and pic_timing, is missing. The standard requires both of them in the stream, unless they are sent by some other means ({ $clause }).
buf-hrd-no-sei-hint = The encoder should probably write these SEI, or not declare a HRD. A remultiplexing tool may have removed them.
buf-dpb-overflow = Too many pictures to keep in the DPB: { $worst } for a size of { $size }, at picture { $picture } (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A decoder sized for this stream may lose pictures, or show them too early ({ $clause }).
buf-dpb-overflow-hint = The DPB size (max_dec_frame_buffering or sps_max_dec_pic_buffering_minus1), or the level if it sets it, may be too small for this stream. Output times that are too late (dpb_output_delay or PTS) would also give this kind of deviation.
buf-vbv-overflow = VBV overflow: { $worst } bits for a buffer of { $size }, at picture { $picture } (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A decoder sized for this stream may lose data ({ $clause }).
buf-vbv-overflow-hint = The rate control of the encoder may not take vbv_buffer_size into account, or the vbv_delay values might be wrong. Remultiplexing that removes stuffing would also give this kind of deviation.
buf-vbv-underflow = VBV underflow: at picture { $picture } (decoding order, from 0), the last bit arrives { $worst }.{ $frac } ms after the removal{ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
}. A decoder sized for this stream may miss this picture ({ $clause }).
buf-vbv-underflow-hint = A picture or a scene may be too large for the declared bit rate and buffer. Limiting the size of pictures in the encoder, or increasing vbv_buffer_size, might be enough.
buf-vbv-rate = VBV input bit rate too high: the vbv_delay values require { $worst } bit/s for { $limit } bit/s declared, from picture { $picture } on (decoding order, from 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } pictures in { $duration } ms)
} ({ $clause }).
buf-vbv-rate-hint = The bit rate of the sequence may be underestimated, or the vbv_delay values were not computed again after the stream was changed. Editing without re-encoding might explain it.
buf-unjudged = Buffers: one or more checks do not judge this picture, and maybe the next ones: { $reason ->
    [backlog] too much data waiting in the simulation, restarted from an empty buffer
    [clock-break] the program clock goes back or jumps here. The buffers restart without their previous contents, and the DPB judges nothing until the next access point
    [no-schedule] the stream announces delays (HRD or vbv_delay), but they are missing or unreadable
    [damaged] data of the picture are missing
    [before-buffering] the stream starts before the first buffering_period SEI, which sets the HRD times
    [buffering-late] the first buffering_period SEI, which sets the HRD times, comes more than 10 s after the start, or at an unknown time
    [unknown-size] the exact size of the pictures is unknown in this container (length prefixes instead of start codes), and the result depends on it
    [hrd-delay] the removal delay (cpb_removal_delay) does not advance or starts again from 0, or the HRD values are out of all proportion
    [decoding-unit] the HRD is declared per decoding unit, and only the one per picture is simulated
    [unknown-duration] the display duration of the previous picture is unknown (reserved pic_struct)
    [loss] packets are lost, and the delays no longer follow on
    [no-stamp] pictures have no timestamp
    [stream-edge] first or last pictures of the stream: the picture before or after them is unknown, and the result depends on it
    [sequence-edge] a sequence starts or ends at this picture, or the check restarts after a loss: the picture before or after it is not known, and the result depends on it
    [unreadable] the header of the picture, or the parameters it refers to, are missing or unreadable
    [unknown-refs] the picture changes what becomes of reference pictures from before the start or before a loss, which are unknown
    [mixed-delays] vbv_delay gives a delay for some pictures and none (0xFFFF) for others
    [removal-late] in low delay, a picture is removed from the VBV later than planned, and the times after it are no longer certain
    [unknown-fill] the stream does not say how much data the VBV holds (vbv_delay = 0xFFFF), and this is only known once it is certainly full: the picture may not be complete in it
    [start-lost] the start of the picture is lost: it is not judged, and is not used to judge the others
    [capture-start] first picture, cut by the start of the capture: nothing is missing from the stream
    [before-pmt] the start of the picture is before the table (PMT) that declares the video, and was not read: the picture is not judged, and is not used to judge the others
    [near-pmt] the start of the picture is before the table (PMT) that declares the video, received less than 0.5 s after the start of the capture: this is normal, and nothing is missing from the stream
    [before-access] the stream starts before the first access point: these pictures cannot be decoded on their own
    [access-late] the first access point comes more than 10 s after the start of the stream
    [before-pcr] the first PCR has not arrived yet: the arrival time of the packets is unknown
    [after-last-pcr] the last PCR has passed: the arrival time of the packets is only estimated
    [pcr-absent] more than one second of the stream has no PCR: the arrival time of the packets is unknown
    [too-many-segments] the program clock has too many breaks: the analysis no longer dates the packets after this point
    [unknown-byte] the end of the picture is known only to the packet, and the result depends on it
    [second-field] the picture is the second field of a pair, and its decoding time is not declared
    [picture-24h] the stream announces 24-hour pictures, without PTS: this one may be one of them
    [variable-rate] the frame rate is variable and not declared
    [unknown-rate] the frame rate is not declared, only measured
    [low-delay] the stream is declared low delay: a picture may arrive late
    [trick-mode] the stream is in trick mode (fast forward or reverse): the normal rules do not apply
    [level-limit] the bit rate or buffer limit of the declared level cannot be used
    [nothing-declared] the declared bit rate or buffer size is zero
    [rate-too-high] the declared bit rate is more than ten times that of the level: the value is probably wrong
    [buffer-too-large] the declared buffer is larger than the maximum of the level, and the model of the standard is then not defined
    [unknown-schedule] the descriptor points to a CPB (target_schedule_idx) that the stream does not declare
    [several-cpbs] the stream declares several CPBs, and nothing says which one the transport follows
    [no-clock] the HRD is declared without its clock (num_units_in_tick and time_scale): its delays have no duration
    [extreme] the HRD values are out of all proportion, and cannot be computed exactly
    [unknown-level] the level is missing or unknown, and the size or bit rate it sets is not declared
    [dpb-too-large] the declared DPB is larger than 16 pictures, the maximum of the standard
    [no-rate] neither timestamps nor a declared frame rate: the pictures have no time
    [encrypted] the video is encrypted: its headers and delays cannot be read
    [unknown-profile] the analysis knows no bit rate and buffer limits for this profile
    [mpeg1] the video is MPEG-1, whose buffer is not simulated
    [maybe-still] the picture may be a still picture, allowed 60 s in the buffers, but the PMT does not declare it
   *[other] unknown reason
}.
buf-unjudged-hint = The rest of the stream may be judged normally. If the cause repeats, checking the timestamps and the packet losses first might help.

# Text export of the Timing tab, and timing and buffer checks not finished (ma-engine)
export-view-title-timing = Timing and buffer defects{ $video }: { $file }
export-timing-video = { $scope ->
    [pid] {" "}(PID { $video })
   *[track] {" "}(track { $video })
}
export-timing-count = Defects found: { $count }
export-timing-pass = { $pass ->
    [timing] Timing analysis
   *[buffers] Buffer check
}{ $video }: { $state ->
    [remote_media] not run (remote content: started on demand)
    [on_demand] not run (started on demand)
    [index_incomplete] not run (indexing stopped before the end)
    [decode_mode] not run yet (waits for the first decoded picture)
    [waiting] not run yet
    [running] running at export time ({ $percent }%)
    [cancelled] stopped at { $percent }%, defects not searched for
    [failed] failed at { $percent }%, defects not searched for
   *[off] not run
}
export-timing-stale = File rewritten since it was opened{ $video }: the timing and buffer results no longer hold. Open it again to analyse it.
export-timing-rules = { $part ->
    [timing] Timing rules turned off in the settings{ $video }
    [buffer] Buffer rules turned off in the settings{ $video }
    [threshold] Drift threshold at 0{ $video }: low margin, cadence offset and audio/video offset not checked
   *[changed] Rules changed since the buffer check{ $video }: its defects are those of the old rules
}
export-timing-missing = Not measured{ $video }: { $curves } ({ $why })
export-timing-curve = { $curve ->
    [margin] margin before decoding
    [cadence] cadence offset
    [av] audio/video offset
    [tb] TB
    [mb] MB
    [eb] EB
    [cpb] CPB
    [dpb] DPB
    [vbv] VBV
    [cpb_estimated] estimated CPB
   *[other] other curve
}
export-timing-unjudged = { $part ->
    [none] Not judged
   *[some] Judged in part
}{ $video }: { $rules }, { $count ->
    [0] unknown number of pictures
    [one] { $count } picture not judged
   *[other] { $count } pictures not judged
} ({ $why })
export-timing-rule = { $rule ->
    [tim-margin-low] Margin before decoding below the threshold
    [tim-pts-before-dts] Display set before decoding (PTS before DTS)
    [tim-dts-not-increasing] Decoding times (DTS) that do not move forward
    [tim-dts-without-pts] DTS written without PTS
    [tim-dts-redundant] DTS written although equal to the PTS
    [tim-pts-missing] PTS missing where it is expected
    [tim-cadence-drift] Gradual offset from the cadence
    [tim-cadence-step] PTS step
    [tim-av-drift] Changing audio/video offset
    [buf-late] Picture arrived after its decoding time (DTS)
    [buf-tb-overflow] Transport buffer (TB) overflow
    [buf-mb-overflow] Multiplexing buffer (MB) overflow
    [buf-eb-overflow] Video buffer (EB) overflow
    [buf-eb-underflow] Picture incomplete in the video buffer (EB) when decoded
    [buf-mb-underflow] Data missing from the multiplexing buffer (MB)
    [buf-tb-not-empty] Transport buffer (TB) never empty for more than one second
    [buf-mb-not-empty] Multiplexing buffer (MB) never empty for more than one second
    [buf-delay] Too much time spent in the buffers
    [buf-au-too-large] Picture larger than the video buffer (EB)
    [buf-cpb-overflow] Declared CPB overflow
    [buf-cpb-underflow] Declared CPB underflow
    [buf-cpb-initial-delay] Inconsistent CPB initial delay
    [buf-cpb-initial-range] CPB initial delay out of range
    [buf-cpb-initial-alt-range] Alternative CPB initial delay out of range
    [tim-hrd-dts] DTS disagrees with the HRD
    [tim-hrd-pts] PTS disagrees with the HRD
    [tim-hrd-output] Uneven output according to the HRD
    [buf-estimated-underflow] Estimated buffer empty too early
    [buf-dpb-overflow] Too many pictures to keep in the DPB
    [buf-vbv-overflow] VBV overflow
    [buf-vbv-underflow] VBV underflow
    [buf-vbv-rate] VBV input rate too high
   *[other] { $rule }
}
export-timing-muted = Above the mute threshold: counted, not listed in the report ({ $rule })
export-hint = Possible fix: { $hint }
export-col-start = Start
export-col-duration = Duration (s)
export-col-decode-index = Picture (decoding order)
export-col-pictures = Pictures
export-col-hint = Possible fix
export-timing-why = { $reason ->
    [no_arrival] this format has no arrival time (it comes from the PCR of a transport stream)
    [no_timestamps] the pictures have no timestamps
    [too_few_pictures] too few pictures to measure
    [variable_rate] variable cadence, picture missing earlier in the sequence or strong jitter
    [no_audio] no audio track to compare
    [unknown_level] the level of the stream is unknown
    [unknown_rate] the cadence is neither declared nor recognised
    [encrypted] the content is encrypted
    [loss] packets may be lost, or a splice is not announced
    [not_copied] a part is not in the local copy
    [damaged] bytes of the picture are lost
    [before_access] before the first access point, as at the start of any capture
    [access_late] no access point in the first 10 seconds
    [before_pcr] before the first clock value (PCR), the arrival time is unknown
    [after_last_pcr] after the last clock value (PCR), the arrival time is estimated
    [pcr_absent] the clock (PCR) is missing for more than one second
    [clock_break] the clock jumps at this point
    [too_many_segments] the clock is cut too often to date the pictures
    [no_stamp] some pictures have no timestamp of their own
    [unknown_duration] the display duration of an earlier picture is unknown
    [unknown_byte] the exact end of the picture in its packet is not known
    [second_field] the decoding time of the second field is not written in the stream
    [picture24h] the stream announces 24-hour pictures, which may go without a timestamp
    [low_delay] the stream declares low delay, which allows a picture to arrive after its decoding time
    [trick_mode] the stream is in trick mode (slow motion, fast forward), which allows a picture to arrive after its decoding time
    [backlog] too much data was waiting in the simulation, which restarted from an empty buffer
    [no_schedule] the stream announces delays (HRD or vbv_delay), but they are missing or unreadable
    [before_buffering] before the first buffering_period SEI, which sets the HRD times, as at the start of any capture
    [buffering_late] the first buffering_period SEI, which sets the HRD times, comes more than 10 s after the start, or at an unknown time
    [hrd_delay] the HRD removal delay (cpb_removal_delay) does not advance or starts again from 0, or the HRD values are out of all proportion
    [decoding_unit] the HRD is declared per decoding unit, and only the one per picture is simulated
    [unknown_size] the exact size of the pictures is unknown in this container, and the result depends on it
    [stream_edge] the picture before the first one, or after the last one, is unknown
    [sequence_edge] a sequence starts or ends in the middle of the stream, or the check restarts after a loss
    [unreadable] picture headers, or the parameters they refer to, are missing or unreadable
    [unknown_refs] pictures depend on references from before the start or before a loss
    [mixed_delays] vbv_delay gives a delay for some pictures and none (0xFFFF) for others
    [removal_late] in low delay, a picture leaves the VBV later than planned, and the times after it are no longer certain
    [level_limit] the bit rate or buffer limit of the declared level cannot be used
    [nothing_declared] the declared bit rate or buffer size is zero
    [rate_too_high] the declared bit rate is more than ten times that of the level, so it is probably wrong
    [buffer_too_large] the declared buffer is larger than the maximum of the level, and the standard no longer defines the model
    [unknown_schedule] the descriptor points to a CPB (target_schedule_idx) that the stream does not declare
    [several_cpbs] the stream declares several CPBs, and nothing says which one the transport follows
    [no_clock] the HRD is declared without its clock (num_units_in_tick and time_scale)
    [extreme] the HRD values are out of all proportion, and cannot be computed exactly
    [dpb_too_large] the declared DPB is larger than 16 pictures, the maximum of the standard
    [no_rate] neither timestamps nor a declared frame rate, so the pictures have no time
    [unknown_profile] the analysis does not know the bit rate and buffer limits of this profile
    [mpeg1] the video is MPEG-1, whose buffer is not simulated
    [maybe_still] a picture may be a still picture, allowed 60 s in the buffers, but the PMT does not say so
    [no_hrd] the stream declares no HRD, which is not an error
    [no_sei] the stream declares a HRD, but not the SEI that give its times
    [unknown_fill] the stream does not say how much data the VBV holds (vbv_delay = 0xFFFF), and this is only known once it is certainly full
    [start_lost] the start of the picture is lost: it is not judged, and is not used to judge the others
    [capture_start] first picture, cut by the start of the capture: nothing is missing from the stream
    [before_pmt] the start of the picture is before the table (PMT) that declares the video, and was not read: the picture is not judged, and is not used to judge the others
    [near_pmt] the start of the picture is before the table (PMT) that declares the video, received less than 0.5 s after the start of the capture: this is normal, and nothing is missing from the stream
   *[other] reason this version cannot name
}
export-diag-title = Media Analyzer diagnostic
export-diag-content = Contents: versions, stream structure, headers of the first packets and of those around the chosen picture if there is one, index, messages, journal, known decoding outcomes
export-diag-content-index = Contents: versions, file structure, picture index, messages, journal, known decoding outcomes
export-diag-content-unopened = Contents: versions, state of the opening (with its error if it failed), journal; headers of the first packets only if the source is a readable local TS
export-diag-absent = Left out: picture, sound, subtitle text, packet contents, real names (files, folders, addresses, services), raw text of FFmpeg errors
export-diag-names = Made-up names: fichier-1 (file), dossier-1 (folder), hote-1 (host), texte-1 (text). The same name always means the same thing in this file.
export-diag-review = Read it through before sending it
export-diag-versions = Versions and system
export-diag-session = Session and decoder
export-diag-container = Container, programs and tracks
export-diag-packets = Packets
export-diag-entries = Picture index
export-diag-messages = Report messages
export-diag-journal = Program log
export-diag-decoding = Decoding around the chosen picture
