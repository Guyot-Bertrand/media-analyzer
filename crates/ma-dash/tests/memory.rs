//! Mémoire de la lecture d'un gros MPD (DASH.PARSE.03). Seul test de ce fichier : il lit le pic
//! de mémoire du **processus** (`VmHWM`), que tout autre test du même binaire fausserait.

use ma_dash::{MAX_MPD_BYTES, Url, parse};
use ma_trace::covers;

#[covers("DASH.PARSE.03")]
#[test]
fn big_segment_list_memory_bounded() {
    let head = "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"><Period><AdaptationSet><Representation id=\"r\" bandwidth=\"1\"><SegmentList timescale=\"1000\" duration=\"2000\">\n";
    let tail = "</SegmentList></Representation></AdaptationSet></Period></MPD>";
    let item = "<SegmentURL media=\"seg-1-00001.m4s\"/>\n";
    let n = (usize::try_from(MAX_MPD_BYTES).unwrap() - head.len() - tail.len()) / item.len();
    let mut text = String::with_capacity(usize::try_from(MAX_MPD_BYTES).unwrap());
    text += head;
    for _ in 0..n {
        text += item;
    }
    text += tail;
    let bytes = text.into_bytes();
    ma_testkit::reset_vm_hwm();
    let before = ma_testkit::vm_hwm();
    let (mpd, f) = parse(&bytes, &Url::parse("http://h/p/manifest.mpd").unwrap()).unwrap();
    let grown = ma_testkit::vm_hwm().saturating_sub(before);
    assert!(f.is_empty(), "{:?}", &f[..f.len().min(3)]);
    let list = mpd.periods[0].adaptation_sets[0].representations[0]
        .segment_info
        .list
        .as_ref()
        .unwrap();
    assert_eq!(list.urls.len(), n);
    assert_eq!(list.urls[1].line, 3);
    assert!(grown < 64 << 20, "{grown}");
}
