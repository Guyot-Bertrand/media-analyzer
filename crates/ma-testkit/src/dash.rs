//! Générateur de fixtures DASH (feature `http`) : copie, dans un dossier temporaire, du dossier
//! d'une entrée DASH du corpus (MPD, init, segments), puis retouches décrites par [`DashSpec`], à
//! servir par [`crate::http::TestServer`] (ou à lire en fichiers).
//!
//! **Éditions du MPD** ([`MpdEdit`]) : appliquées au texte, dans l'ordre ; le reste du MPD est
//! gardé octet pour octet. `Replace` remplace la 1re occurrence de `from` ; `InsertAfter` écrit
//! `xml` juste après la 1re occurrence de `anchor`. Un texte introuvable fait échouer la fixture.
//!
//! **Segments** : `(Representation@id, numéro)` désigne le segment de média dont l'URL se tire du
//! MPD **d'origine** : `SegmentTemplate@media` de la Representation (ou de son `AdaptationSet`),
//! `$RepresentationID$` et `$Number$` (avec ou sans `%0<n>d`) remplacés ; sans modèle, le
//! `SegmentURL@media` de rang `numéro − startNumber` (1 par défaut) de sa `SegmentList`. Un modèle
//! en `$Time$` n'est pas pris en charge (échec explicite). Chemins relatifs au dossier du MPD ;
//! les `BaseURL` sont ignorées. Limites (aucune ne touche le corpus actuel) : un `SegmentTemplate`
//! posé au niveau de la `Period` n'est pas lu ; sans modèle propre, une Representation prend le
//! dernier `SegmentTemplate` écrit entre l'ouverture de son `AdaptationSet` et elle, qui peut être
//! celui d'une Representation sœur ; un `id` répété d'une `Period` à l'autre désigne la première.
//!
//! **Retouches d'un segment** : `removed` le retire du dossier (404 du serveur) ; `tfdt_shift`
//! ajoute le décalage (ticks du timescale de la piste) au `tfdt` de chaque `moof` ; `inflate`
//! ajoute une boîte `free` de la taille donnée (en-tête compris, au moins 8) en fin de segment ;
//! `emsg` écrit la boîte en tête du segment, après son `styp` s'il y en a un.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use url::Url;

use crate::bmff::{EmsgSpec, emsg_box, insert_top, shift_tfdt, top_level};
use crate::http::TestServer;

/// Édition du texte d'un MPD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MpdEdit {
    /// 1re occurrence de `from` remplacée par `to`.
    Replace { from: String, to: String },
    /// `xml` inséré juste après la 1re occurrence de `anchor`.
    InsertAfter { anchor: String, xml: String },
}

/// Description d'une fixture DASH. Clés des segments : `(Representation@id, numéro)`.
#[derive(Debug, Clone, PartialEq)]
pub struct DashSpec {
    /// Nom d'une entrée DASH du corpus (`[file.dash]`).
    pub source: String,
    /// Éditions du texte du MPD, dans l'ordre.
    pub edits: Vec<MpdEdit>,
    /// Segments listés mais absents du dossier : 404 du serveur.
    pub removed: Vec<(String, u64)>,
    /// Décalage du `tfdt` de chaque `moof` du segment, en ticks du timescale de la piste.
    pub tfdt_shift: Vec<((String, u64), i64)>,
    /// Octets de `free` ajoutés en fin de segment (taille de la boîte, au moins 8).
    pub inflate: Vec<((String, u64), u32)>,
    /// `emsg` écrits en tête du segment, après son `styp` ; `before_fragment` ignoré.
    pub emsg: Vec<((String, u64), EmsgSpec)>,
}

impl DashSpec {
    /// Fixture de `source` sans retouche.
    #[must_use]
    pub fn new(source: &str) -> DashSpec {
        DashSpec {
            source: source.to_string(),
            edits: Vec::new(),
            removed: Vec::new(),
            tfdt_shift: Vec::new(),
            inflate: Vec::new(),
            emsg: Vec::new(),
        }
    }
}

/// Fixture écrite dans un dossier temporaire (supprimé au `Drop`). Voir le module.
#[derive(Debug)]
pub struct DashFixture {
    pub dir: tempfile::TempDir,
    /// Chemin du MPD écrit.
    pub mpd: PathBuf,
    /// Texte du MPD d'origine (résolution des segments).
    original: String,
}

impl DashFixture {
    /// Écrit la fixture décrite par `spec`.
    ///
    /// # Panics
    /// Source inconnue, sans `[file.dash]` ou absente du corpus ; édition dont le texte est
    /// introuvable ; segment introuvable ; écriture en échec.
    #[must_use]
    pub fn build(spec: &DashSpec) -> DashFixture {
        let entry = crate::manifest(&spec.source);
        let layout = entry
            .dash()
            .unwrap_or_else(|| panic!("{} : [file.dash] attendu", spec.source));
        let src_mpd = crate::corpus_file(&spec.source);
        let src_dir = src_mpd.parent().expect("MPD sans dossier");
        let dir = tempfile::Builder::new()
            .prefix("ma-test-dash-")
            .tempdir()
            .expect("dossier temporaire de la fixture DASH");
        copy_dir(src_dir, dir.path());
        let mpd = dir.path().join(&layout.mpd);
        let original = std::fs::read_to_string(&mpd).expect("MPD lisible en UTF-8");
        let mut text = original.clone();
        for e in &spec.edits {
            text = apply_edit(&text, e);
        }
        std::fs::write(&mpd, &text).expect("MPD");
        let fx = DashFixture { dir, mpd, original };
        let mut keys: Vec<&(String, u64)> = spec
            .tfdt_shift
            .iter()
            .map(|(k, _)| k)
            .chain(spec.inflate.iter().map(|(k, _)| k))
            .chain(spec.emsg.iter().map(|(k, _)| k))
            .collect();
        keys.sort();
        keys.dedup();
        for key in keys {
            let path = fx.path(&key.0, key.1);
            let mut seg = std::fs::read(&path)
                .unwrap_or_else(|e| panic!("segment {key:?} ({}) : {e}", path.display()));
            for (_, shift) in spec.tfdt_shift.iter().filter(|(k, _)| k == key) {
                let moofs = top_level(&seg).iter().filter(|t| t.1 == *b"moof").count();
                for f in 0..moofs {
                    shift_tfdt(&mut seg, f, *shift);
                }
            }
            let boxes: Vec<u8> = spec
                .emsg
                .iter()
                .filter(|(k, _)| k == key)
                .flat_map(|(_, e)| emsg_box(e))
                .collect();
            if !boxes.is_empty() {
                let after_styp = top_level(&seg)
                    .first()
                    .filter(|t| t.1 == *b"styp")
                    .map_or(0, |t| t.0 + t.2);
                insert_top(&mut seg, after_styp, &boxes);
            }
            for (_, size) in spec.inflate.iter().filter(|(k, _)| k == key) {
                assert!(*size >= 8, "boîte free d'au moins 8 octets");
                seg.extend_from_slice(&size.to_be_bytes());
                seg.extend_from_slice(b"free");
                seg.resize(seg.len() + (*size as usize - 8), 0);
            }
            std::fs::write(&path, seg).expect("segment");
        }
        for (rep, n) in &spec.removed {
            std::fs::remove_file(fx.path(rep, *n)).expect("segment à retirer");
        }
        fx
    }

    /// URL du MPD sur `server` (servant [`DashFixture::dir`]).
    #[must_use]
    pub fn url(&self, server: &TestServer) -> Url {
        server.url(&self.relative(&self.mpd))
    }

    /// Chemin, relatif au dossier de la fixture, du segment `number` de la Representation `rep`.
    ///
    /// # Panics
    /// Segment introuvable dans le MPD d'origine (voir le module).
    #[must_use]
    pub fn segment(&self, rep: &str, number: u64) -> String {
        let mpd_dir = self.relative(self.mpd.parent().expect("MPD sans dossier"));
        let rel = segment_url(&self.original, rep, number);
        if mpd_dir.is_empty() {
            rel
        } else {
            format!("{mpd_dir}/{rel}")
        }
    }

    /// Chemin du segment `number` de la Representation `rep` dans la fixture.
    #[must_use]
    pub fn path(&self, rep: &str, number: u64) -> PathBuf {
        self.dir.path().join(self.segment(rep, number))
    }

    fn relative(&self, p: &Path) -> String {
        p.strip_prefix(self.dir.path())
            .expect("chemin hors de la fixture")
            .to_string_lossy()
            .replace('\\', "/")
    }
}

/// Copie récursive de `from` dans `to` (existant).
fn copy_dir(from: &Path, to: &Path) {
    for d in std::fs::read_dir(from).expect("dossier de l'entrée DASH") {
        let d = d.expect("entrée de dossier");
        let target = to.join(d.file_name());
        if d.file_type().expect("type de fichier").is_dir() {
            std::fs::create_dir_all(&target).expect("sous-dossier");
            copy_dir(&d.path(), &target);
        } else {
            std::fs::copy(d.path(), &target).expect("copie d'un fichier");
        }
    }
}

fn apply_edit(text: &str, e: &MpdEdit) -> String {
    match e {
        MpdEdit::Replace { from, to } => {
            assert!(text.contains(from.as_str()), "MPD : « {from} » introuvable");
            text.replacen(from.as_str(), to, 1)
        }
        MpdEdit::InsertAfter { anchor, xml } => {
            let at = text
                .find(anchor.as_str())
                .unwrap_or_else(|| panic!("MPD : « {anchor} » introuvable"))
                + anchor.len();
            format!("{}{xml}{}", &text[..at], &text[at..])
        }
    }
}

/// Valeur de l'attribut `name` de la balise ouvrante qui commence à `tag` (texte jusqu'au `>`).
fn attr(tag: &str, name: &str) -> Option<String> {
    let end = tag.find('>').unwrap_or(tag.len());
    let head = &tag[..end];
    let mut from = 0;
    while let Some(i) = head[from..].find(name) {
        let at = from + i;
        let before = head[..at].chars().last();
        let rest = head[at + name.len()..].trim_start();
        if before.is_some_and(char::is_whitespace) && rest.starts_with('=') {
            let rest = rest[1..].trim_start();
            let q = rest.chars().next()?;
            let body = &rest[1..];
            return body.find(q).map(|e| body[..e].to_string());
        }
        from = at + name.len();
    }
    None
}

/// URL relative du segment `number` de la Representation `rep` dans le MPD `text`.
fn segment_url(text: &str, rep: &str, number: u64) -> String {
    let start = text
        .match_indices("<Representation")
        .map(|(i, _)| i)
        .find(|&i| attr(&text[i..], "id").as_deref() == Some(rep))
        .unwrap_or_else(|| panic!("MPD : Representation « {rep} » introuvable"));
    let open_end = start + text[start..].find('>').expect("balise non fermée");
    let self_closing = text[..open_end].ends_with('/');
    let body_end = if self_closing {
        open_end
    } else {
        open_end
            + text[open_end..]
                .find("</Representation>")
                .expect("Representation non fermée")
    };
    let body = &text[open_end..body_end];
    let set_start = text[..start].rfind("<AdaptationSet").unwrap_or(0);
    let template = body
        .find("<SegmentTemplate")
        .map(|i| &body[i..])
        .or_else(|| {
            text[set_start..start]
                .rfind("<SegmentTemplate")
                .map(|i| &text[set_start + i..])
        });
    if let Some(t) = template.and_then(|t| attr(t, "media")) {
        assert!(
            !t.contains("$Time$"),
            "MPD : modèle en $Time$ non pris en charge par la fixture"
        );
        return expand(&t, rep, number);
    }
    let list = body
        .find("<SegmentList")
        .unwrap_or_else(|| panic!("MPD : ni modèle ni liste pour « {rep} »"));
    let first: u64 =
        attr(&body[list..], "startNumber").map_or(1, |s| s.parse().expect("startNumber"));
    let k = usize::try_from(number.checked_sub(first).expect("numéro avant startNumber"))
        .expect("rang");
    let url_at = body[list..]
        .match_indices("<SegmentURL")
        .nth(k)
        .unwrap_or_else(|| panic!("MPD : segment {number} de « {rep} » hors de la liste"))
        .0;
    attr(&body[list + url_at..], "media").expect("SegmentURL@media")
}

/// Modèle `t` développé (`$RepresentationID$`, `$Number$`, `$Number%0<n>d$`, `$$`).
fn expand(t: &str, rep: &str, number: u64) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let j = after.find('$').expect("modèle : « $ » non fermé");
        let id = &after[..j];
        match id {
            "" => out.push('$'),
            "RepresentationID" => out.push_str(rep),
            "Number" => out.push_str(&number.to_string()),
            _ if id.starts_with("Number%0") && id.ends_with('d') => {
                let w: usize = id["Number%0".len()..id.len() - 1]
                    .parse()
                    .expect("largeur du format");
                let _ = write!(out, "{number:0w$}");
            }
            _ => panic!("modèle : identifiant « {id} » non pris en charge"),
        }
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MPD: &str = r#"<MPD><Period><AdaptationSet id="0">
<SegmentTemplate initialization="init-$RepresentationID$.m4s" media="seg-$RepresentationID$-$Number%03d$.m4s" startNumber="1"/>
<Representation id="0" bandwidth="1"/>
<Representation id="1" bandwidth="2"><SegmentTemplate media="x/$RepresentationID$/$Number$.m4s"/></Representation>
</AdaptationSet><AdaptationSet><Representation id="a" bandwidth="3"><SegmentList startNumber="0">
<SegmentURL media="a0.m4s"/><SegmentURL media="a1.m4s"/></SegmentList></Representation></AdaptationSet></Period></MPD>"#;

    #[test]
    fn segment_urls_from_template_and_list() {
        assert_eq!(segment_url(MPD, "0", 7), "seg-0-007.m4s");
        assert_eq!(segment_url(MPD, "1", 12), "x/1/12.m4s");
        assert_eq!(segment_url(MPD, "a", 1), "a1.m4s");
    }

    #[test]
    fn edits_apply_in_order() {
        let t = apply_edit(
            "<a><b/></a>",
            &MpdEdit::InsertAfter {
                anchor: "<b/>".into(),
                xml: "<c/>".into(),
            },
        );
        let t = apply_edit(
            &t,
            &MpdEdit::Replace {
                from: "<c/>".into(),
                to: "<d/>".into(),
            },
        );
        assert_eq!(t, "<a><b/><d/></a>");
    }
}
