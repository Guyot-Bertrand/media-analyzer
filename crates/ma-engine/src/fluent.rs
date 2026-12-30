//! Rendu Fluent côté moteur : texte de la recherche plein texte du rapport (index de la base,
//! `ma_store::TextRenderer`) et de l'export texte du rapport (`export/text.rs`).
//!
//! Les catalogues `locales/{fr,en}/engine.ftl` sont inclus à la compilation (`include_str!`).
//! Le rendu ne panique jamais et ne rend jamais de texte vide :
//! - un identifiant absent du catalogue (ou sans valeur) rend l'identifiant lui-même ;
//! - une variable absente reste visible (`{$pid}`, rendu de Fluent) ;
//! - aucune marque d'isolation bidirectionnelle (`set_use_isolating(false)`) : le texte est
//!   indexé et écrit tel quel.

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use ma_store::{StoredMessage, TextRenderer};
use unic_langid::LanguageIdentifier;

use crate::api::{Locale, MsgRef, ParamValue};
use crate::convert;

pub(crate) const FR: &str = include_str!("../../../locales/fr/engine.ftl");
const EN: &str = include_str!("../../../locales/en/engine.ftl");

/// Rendu des messages dans une langue.
pub(crate) struct Renderer {
    bundle: FluentBundle<FluentResource>,
}

/// Charge le catalogue `source` dans `bundle` ; rend les fautes de lecture puis de chargement.
fn load(bundle: &mut FluentBundle<FluentResource>, source: &str) -> Vec<String> {
    let (resource, mut errors) = match FluentResource::try_new(source.to_owned()) {
        Ok(r) => (r, Vec::new()),
        Err((r, errs)) => (r, errs.iter().map(|e| format!("{e:?}")).collect()),
    };
    if let Err(errs) = bundle.add_resource(resource) {
        errors.extend(errs.iter().map(|e| format!("{e:?}")));
    }
    errors
}

impl Renderer {
    pub fn new(lang: Locale) -> Renderer {
        let (tag, source) = match lang {
            Locale::Fr => ("fr", FR),
            Locale::En => ("en", EN),
        };
        let id: LanguageIdentifier = tag.parse().unwrap_or_default();
        let mut bundle = FluentBundle::new_concurrent(vec![id]);
        bundle.set_use_isolating(false);
        // En production, un catalogue fautif garde ses entrées lisibles (la première d'un doublon
        // reste) ; en débogage, la faute est signalée (`catalogs_load_without_errors`).
        let errors = load(&mut bundle, source);
        debug_assert!(errors.is_empty(), "catalogue « {tag} » fautif : {errors:?}");
        Renderer { bundle }
    }

    /// Texte du message `m`.
    pub fn render(&self, m: &MsgRef) -> String {
        let Some(pattern) = self.bundle.get_message(&m.id).and_then(|f| f.value()) else {
            return m.id.clone();
        };
        let mut args = FluentArgs::new();
        for (k, v) in &m.params {
            args.set(k.as_str(), value(v));
        }
        let mut errors = Vec::new();
        let text = self
            .bundle
            .format_pattern(pattern, Some(&args), &mut errors);
        if text.trim().is_empty() {
            m.id.clone()
        } else {
            text.into_owned()
        }
    }
}

fn value(v: &ParamValue) -> FluentValue<'_> {
    match v {
        ParamValue::Int(i) => FluentValue::from(*i),
        ParamValue::UInt(u) => FluentValue::from(*u),
        ParamValue::Pid(p) => FluentValue::from(*p),
        ParamValue::Text(t) => FluentValue::from(t.as_str()),
    }
}

impl TextRenderer for Renderer {
    fn render(&self, m: &StoredMessage) -> String {
        Renderer::render(
            self,
            &MsgRef {
                id: m.id.clone(),
                params: m
                    .params
                    .iter()
                    .map(|(k, v)| (k.clone(), convert::param(v)))
                    .collect(),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::{Family, Param, Severity};

    fn msg(id: &str, params: Vec<(&str, ParamValue)>) -> MsgRef {
        MsgRef {
            id: id.to_owned(),
            params: params.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        }
    }

    #[test]
    fn catalogs_load_without_errors() {
        for (tag, source) in [("fr", FR), ("en", EN)] {
            assert!(
                FluentResource::try_new(source.to_owned()).is_ok(),
                "catalogue « {tag} » illisible"
            );
            let mut bundle = FluentBundle::new_concurrent(vec![tag.parse().unwrap()]);
            assert_eq!(load(&mut bundle, source), Vec::<String>::new(), "{tag}");
        }
        // Une faute est bien rendue (doublon d'identifiant).
        let mut bundle = FluentBundle::new_concurrent(vec!["fr".parse().unwrap()]);
        assert!(load(&mut bundle, "a = 1\n").is_empty(), "catalogue sain");
        assert_eq!(load(&mut bundle, "a = 2\n").len(), 1);
        assert_eq!(load(&mut bundle, "a = {\n").len(), 1);
    }

    #[test]
    fn a_long_loss_of_one_picture_is_singular() {
        let read = |lang, n| {
            let params = vec![
                ("pid", ParamValue::Pid(256)),
                ("count", ParamValue::UInt(n)),
            ];
            Renderer::new(lang).render(&msg("ts-picture-missing-about", params))
        };
        for (lang, n, want) in [
            (Locale::Fr, 1, "environ 1 image manque, montrée"),
            (Locale::Fr, 40, "environ 40 images manquent, montrées"),
            (Locale::En, 1, "about 1 picture is missing, shown"),
            (Locale::En, 40, "about 40 pictures are missing, shown"),
        ] {
            let text = read(lang, n);
            assert!(text.contains(want), "{text}");
        }
    }

    #[test]
    fn renders_in_both_languages_without_isolation_marks() {
        let m = msg(
            "ts-cc-gap",
            vec![
                ("pid", ParamValue::Pid(256)),
                ("expected", ParamValue::UInt(3)),
                ("got", ParamValue::Int(5)),
            ],
        );
        assert_eq!(
            Renderer::new(Locale::Fr).render(&m),
            "Rupture du compteur de continuité sur le PID\u{a0}256\u{a0}: attendu\u{a0}3, reçu\u{a0}5."
        );
        assert_eq!(
            Renderer::new(Locale::En).render(&m),
            "Continuity counter break on PID 256: expected 3, got 5."
        );
    }

    /// Profil et niveau inconnus (0) : le texte ne les montre pas (z2-I4).
    #[ma_trace::covers("HLS.CHECK.09")]
    #[test]
    fn unknown_codec_profile_is_not_shown() {
        let text = |id, lang, profile, level| {
            Renderer::new(lang).render(&msg(
                id,
                vec![
                    ("declared", ParamValue::Text("hvc1".to_owned())),
                    ("codec", ParamValue::Text("avc1".to_owned())),
                    ("profile", ParamValue::UInt(profile)),
                    ("level", ParamValue::UInt(level)),
                ],
            ))
        };
        for id in ["hls-codecs-mismatch", "dash-codecs-mismatch"] {
            for lang in [Locale::Fr, Locale::En] {
                let unknown = text(id, lang, 0, 0);
                assert!(unknown.ends_with("avc1."), "{unknown}");
                let known = text(id, lang, 100, 30);
                assert!(known.contains("100") && known.contains("30"), "{known}");
            }
        }
    }

    /// Paramètres de contexte (`ma_core::CONTEXT_PARAMS`) : absents de la phrase, ignorés au
    /// rendu.
    #[test]
    fn context_params_do_not_change_the_text() {
        let base = vec![
            ("duration", ParamValue::Text("6.6".to_owned())),
            ("target", ParamValue::UInt(6)),
        ];
        let mut with_context = base.clone();
        with_context.push(("playlist", ParamValue::Text("variant:0".to_owned())));
        with_context.push(("line", ParamValue::UInt(6)));
        for lang in [Locale::Fr, Locale::En] {
            let r = Renderer::new(lang);
            let plain = r.render(&msg("hls-extinf-over-target", base.clone()));
            assert!(plain.contains("6.6") && !plain.contains("{$"), "{plain}");
            assert_eq!(
                r.render(&msg("hls-extinf-over-target", with_context.clone())),
                plain
            );
        }
    }

    /// Règles de timing : chaque cas se rend en entier dans les deux langues, piste comprise.
    #[ma_trace::covers("RPT.HINT.01")]
    #[test]
    fn timing_rules_render_in_full() {
        let text = |t: &str| ParamValue::Text(t.to_owned());
        for lang in [Locale::Fr, Locale::En] {
            let r = Renderer::new(lang);
            for (id, name, cases) in [
                ("tim-margin-low", "side", ["late", "early"]),
                ("tim-pts-before-dts", "", ["", ""]),
                ("tim-dts-not-increasing", "change", ["same", "back"]),
                ("tim-dts-without-pts", "", ["", ""]),
                ("tim-dts-redundant", "", ["", ""]),
                ("tim-pts-missing", "place", ["start", "break"]),
                ("tim-cadence-drift", "side", ["late", "early"]),
                ("tim-cadence-step", "side", ["late", "early"]),
                ("tim-av-drift", "side", ["late", "early"]),
                ("buf-late", "", ["", ""]),
            ] {
                for case in cases {
                    for count in [1, 3] {
                        let m = msg(
                            id,
                            vec![
                                (name, text(case)),
                                ("threshold", ParamValue::UInt(40)),
                                ("worst", ParamValue::UInt(38)),
                                ("frac", text("004")),
                                ("picture", ParamValue::UInt(7)),
                                ("count", ParamValue::UInt(count)),
                                ("duration", ParamValue::UInt(80)),
                                ("clause", text("§2")),
                            ],
                        );
                        let t = r.render(&m);
                        assert!(t != id && !t.contains(['{', '}']), "{id} : {t}");
                        if id != "tim-pts-missing" {
                            assert_eq!(t.contains("80 ms"), count > 1, "{id} : {t}");
                        }
                    }
                }
                let hint = format!("{id}-hint");
                assert_ne!(r.render(&msg(&hint, vec![])), hint);
            }
        }
    }

    /// « buffer » coupée, `buf-late` se tait : l'avertissement de marge dit alors lui-même le retard, et non
    /// une marge positive.
    #[ma_trace::covers("TIME.MARGIN.02", "UI.TIMING.08")]
    #[test]
    fn late_margin_reads_as_late_without_the_buffer_rules() {
        use ma_core::{Codec, EpisodeTracker, StampFlags};
        use ma_timing::{AuTimes, Families, Reading, TICKS, TimingRules};

        let read = |margin, lang| {
            let families = Families {
                timing: true,
                buffer: false,
            };
            let mut rules = TimingRules::new(40, None).only(families);
            let mut out = EpisodeTracker::default();
            rules.push(
                &AuTimes {
                    decode_idx: 7,
                    pts: Some(7200),
                    dts: Some(3600),
                    stamps: Some(
                        StampFlags::OWN_PES
                            .with(StampFlags::PTS)
                            .with(StampFlags::DTS),
                    ),
                    margin: Reading::Value(margin),
                    ..AuTimes::default()
                },
                &mut out,
            );
            let list = out.finish().list;
            assert_eq!(list.len(), 1);
            let m = ma_timing::messages::message(&list[0], 40, Codec::H264);
            assert_eq!((m.id, m.severity), ("tim-margin-low", Severity::Warning));
            Renderer::new(lang).render(&crate::convert::message(&m))
        };
        let ms = TICKS / 1000;
        for (margin, fr, en) in [
            // Arrondi en s'éloignant de zéro : 38 ms et un tick.
            (
                -38 * ms - 1,
                "38,001 ms après son instant de décodage",
                "38.001 ms after its decoding instant",
            ),
            (-314, "0,012 ms après", "0.012 ms after"),
        ] {
            let text = read(margin, Locale::Fr);
            assert!(text.starts_with("Image arrivée trop tard"), "{text}");
            assert!(text.contains(fr) && text.contains("image 7"), "{text}");
            assert!(!text.contains("si la marge baisse"), "{text}");
            let text = read(margin, Locale::En);
            assert!(text.starts_with("Picture arrived too late"), "{text}");
            assert!(text.contains(en) && text.contains("picture 7"), "{text}");
            assert!(!text.contains("if the margin keeps"), "{text}");
        }
        // Pas en retard : le texte de toujours, arrondi vers zéro.
        for (margin, value) in [
            (38 * ms + 26, "38,000 ms au plus bas"),
            (-313, "0,000 ms au plus bas"),
        ] {
            let text = read(margin, Locale::Fr);
            assert!(text.starts_with("Marge avant décodage faible"), "{text}");
            assert!(text.contains(value), "{text}");
        }
        // Message rangé avant ce paramètre.
        let old = Renderer::new(Locale::Fr).render(&msg("tim-margin-low", vec![]));
        assert!(old.starts_with("Marge avant décodage faible"), "{old}");
    }

    /// Règles des buffers : de même, et chaque raison de ne pas juger.
    #[ma_trace::covers("RPT.HINT.01", "TSTD.OVER.01")]
    #[test]
    fn buffer_rules_render_in_full() {
        let text = |t: &str| ParamValue::Text(t.to_owned());
        for lang in [Locale::Fr, Locale::En] {
            let r = Renderer::new(lang);
            for id in [
                "buf-tb-overflow",
                "buf-mb-overflow",
                "buf-eb-overflow",
                "buf-eb-underflow",
                "buf-mb-underflow",
                "buf-tb-not-empty",
                "buf-mb-not-empty",
                "buf-delay",
                "buf-au-too-large",
            ] {
                for count in [1, 3] {
                    let t = r.render(&msg(
                        id,
                        vec![
                            ("worst", ParamValue::UInt(513)),
                            ("frac", text("004")),
                            ("size", ParamValue::UInt(512)),
                            ("limit", ParamValue::UInt(10)),
                            ("picture", ParamValue::UInt(7)),
                            ("count", ParamValue::UInt(count)),
                            ("duration", ParamValue::UInt(80)),
                            ("clause", text("§2")),
                        ],
                    ));
                    assert!(t != id && !t.contains(['{', '}']), "{id} : {t}");
                    assert!(t.contains("513") && t.contains("(§2)"), "{id} : {t}");
                    assert_eq!(t.contains("80 ms"), count > 1, "{id} : {t}");
                }
            }
            // Images envoyées d'un bloc : TB et MB débordent ensemble, pour la même cause.
            let hint = r.render(&msg("buf-mb-overflow-hint", vec![]));
            assert!(hint.contains("(TB)"), "{hint}");
            let reason = |code| r.render(&msg("buf-unjudged", vec![("reason", text(code))]));
            let other = reason("other");
            let mut texts = std::collections::BTreeSet::new();
            for code in every_reason() {
                let t = reason(code);
                assert!(t != other && !t.contains(['{', '}']), "{code} : {t}");
                assert!(texts.insert(t), "{code} : texte en double");
            }
        }
    }

    /// Codes de chaque [`Reason`] : le `match` ne laisse passer aucune variante nouvelle.
    fn every_reason() -> Vec<&'static str> {
        use ma_buffer::NoModel as N;
        use ma_buffer::messages::Reason;
        let models = [
            N::LevelLimit,
            N::NothingDeclared,
            N::RateTooHigh,
            N::BufferTooLarge,
            N::UnknownSchedule,
            N::SeveralCpbs,
            N::NoClock,
            N::Extreme,
            N::UnknownLevel,
            N::DpbTooLarge,
            N::UnknownRate,
        ];
        for (n, m) in models.iter().enumerate() {
            let rank = match m {
                N::LevelLimit => 0,
                N::NothingDeclared => 1,
                N::RateTooHigh => 2,
                N::BufferTooLarge => 3,
                N::UnknownSchedule => 4,
                N::SeveralCpbs => 5,
                N::NoClock => 6,
                N::Extreme => 7,
                N::UnknownLevel => 8,
                N::DpbTooLarge => 9,
                N::UnknownRate => 10,
            };
            assert_eq!(n, rank);
        }
        let own = [
            Reason::Encrypted,
            Reason::UnknownProfile,
            Reason::Mpeg1,
            Reason::MaybeStill,
        ];
        let whys = ma_core::UnjudgedWhy::ALL.iter().map(|&w| Reason::Why(w));
        let all = whys.chain(models.map(Reason::Model)).chain(own);
        all.map(Reason::code).collect()
    }

    #[test]
    fn hrd_rules_render_in_full() {
        let text = |t: &str| ParamValue::Text(t.to_owned());
        for lang in [Locale::Fr, Locale::En] {
            let r = Renderer::new(lang);
            for id in [
                "buf-cpb-overflow",
                "buf-cpb-underflow",
                "buf-cpb-initial-delay",
                "buf-cpb-initial-range",
                "buf-cpb-initial-alt-range",
                "tim-hrd-dts",
                "tim-hrd-pts",
                "tim-hrd-output",
                "buf-estimated-underflow",
            ] {
                let mut seen = std::collections::BTreeSet::new();
                for (hrd, side, kind, source) in [
                    ("nal", "early", "zero", "declared"),
                    ("vcl", "late", "long", "level"),
                    ("vcl", "short", "long", "level"),
                ] {
                    let t = r.render(&msg(
                        id,
                        vec![
                            ("hrd", text(hrd)),
                            ("index", ParamValue::UInt(2)),
                            ("side", text(side)),
                            ("kind", text(kind)),
                            ("source", text(source)),
                            ("worst", ParamValue::UInt(513)),
                            ("frac", text("004")),
                            ("size", ParamValue::UInt(512)),
                            ("rate", ParamValue::UInt(9_000)),
                            ("max", ParamValue::UInt(100)),
                            ("max_frac", text("011")),
                            ("found", ParamValue::UInt(3)),
                            ("found_frac", text("040001")),
                            ("expected", ParamValue::UInt(2)),
                            ("expected_frac", text("000001")),
                            ("picture", ParamValue::UInt(7)),
                            ("count", ParamValue::UInt(3)),
                            ("duration", ParamValue::UInt(80)),
                            ("clause", text("§2")),
                        ],
                    ));
                    assert!(t != id && !t.contains(['{', '}']), "{id} : {t}");
                    assert!(t.contains("80 ms") && t.contains(" 7"), "{id} : {t}");
                    assert_eq!(
                        t.contains("513"),
                        !t.contains("interdit") && !t.contains("forbidden"),
                        "{id} : {t}"
                    );
                    assert_eq!(
                        t.contains("(§2)"),
                        id != "buf-estimated-underflow",
                        "{id} : {t}"
                    );
                    seen.insert(t);
                }
                // Chaque variante a son texte.
                assert!(seen.len() > 1, "{id}");
            }
            let t = r.render(&msg("buf-hrd-no-sei", vec![("clause", text("§2"))]));
            // La norme demande ces SEI : ne jamais dire que leur absence n'est pas une erreur.
            assert!(t.contains("(§2)") && t.contains("buffering_period"), "{t}");
            assert!(!t.contains("pas une erreur") && !t.contains("not an error"));
        }
    }

    /// Messages DASH avec tous leurs paramètres : `what` (`dash-adaptationset-mixed`) vaut
    /// `what`, les autres le texte `"x"`.
    fn dash_msg(id: &str, what: &str) -> MsgRef {
        let def = ma_dash::messages::MESSAGES
            .iter()
            .find(|m| m.id == id)
            .unwrap_or_else(|| panic!("{id} absent de ma_dash::messages::MESSAGES"));
        msg(
            id,
            def.params
                .iter()
                .map(|p| {
                    let v = if *p == "what" { what } else { "x" };
                    (*p, ParamValue::Text(v.to_owned()))
                })
                .collect(),
        )
    }

    /// Règles DASH-IF IOP (`ma_dash::IOP_RULES`, DASH.CHECK.10) : le texte rendu par Fluent, en
    /// FR et en EN, se termine par « (DASH-IF IOP) » ; les variantes ISO de
    /// `dash-adaptationset-mixed` ne le portent pas.
    #[ma_trace::covers("DASH.CHECK.10")]
    #[test]
    fn dash_iop_rules_render_with_suffix() {
        for lang in [Locale::Fr, Locale::En] {
            let r = Renderer::new(lang);
            for id in ma_dash::IOP_RULES {
                let t = r.render(&dash_msg(id, "codec"));
                assert!(t.ends_with("(DASH-IF IOP)"), "{id} : {t}");
                assert!(!t.contains("{$"), "{id} : {t}");
            }
            for what in ["content_type", "container"] {
                let t = r.render(&dash_msg("dash-adaptationset-mixed", what));
                assert!(t.ends_with("(ISO/IEC 23009-1)"), "{what} : {t}");
            }
        }
    }

    /// `dash-sidx-straddles-period` sort aussi d'un MPD à une seule Period (durée arrondie) : le
    /// texte n'affirme pas qu'il y a une Period voisine.
    #[test]
    fn dash_straddling_segment_supposes_no_neighbor() {
        let m = msg(
            "dash-sidx-straddles-period",
            vec![
                ("count", ParamValue::UInt(1)),
                ("period", ParamValue::UInt(0)),
            ],
        );
        for (lang, end) in [
            (Locale::Fr, "dans une Period voisine, s'il y en a une."),
            (Locale::En, "in a neighboring Period, if there is one."),
        ] {
            let t = Renderer::new(lang).render(&m);
            assert!(t.ends_with(end), "{t}");
        }
    }

    /// Valeurs DASH absentes (`"none"`) : rendues par un libellé, jamais « none ».
    #[test]
    fn dash_absent_values_render_as_words() {
        let live = msg(
            "dash-live-mpd",
            vec![
                ("availability_start", ParamValue::Text("none".to_owned())),
                ("minimum_update_period", ParamValue::UInt(2000)),
                (
                    "time_shift_buffer_depth",
                    ParamValue::Text("none".to_owned()),
                ),
            ],
        );
        let prot = |v: &str| {
            msg(
                "dash-protected",
                vec![
                    (
                        "scheme",
                        ParamValue::Text("urn:mpeg:dash:mp4protection:2011".to_owned()),
                    ),
                    ("value", ParamValue::Text(v.to_owned())),
                    ("kid", ParamValue::Text(v.to_owned())),
                    ("systems", ParamValue::Text(v.to_owned())),
                ],
            )
        };
        for (lang, ms, absent, no_kid) in [
            (Locale::Fr, "2000\u{a0}ms", "absent", "sans default_KID"),
            (Locale::En, "2000 ms", "absent", "no default_KID"),
        ] {
            let r = Renderer::new(lang);
            let t = r.render(&live);
            assert!(
                t.contains(ms) && t.contains(absent) && !t.contains("none"),
                "{t}"
            );
            let t = r.render(&prot("none"));
            assert!(
                t.contains(no_kid) && !t.contains("none") && !t.contains("()"),
                "{t}"
            );
            let t = r.render(&prot("cenc"));
            assert!(
                t.contains("(cenc)") && t.contains("default_KID cenc"),
                "{t}"
            );
        }
    }

    /// `mp4-encrypted` (Ruling 30 de M8b) : texte propre quand le KID ou les systèmes manquent.
    #[test]
    fn mp4_encrypted_renders_with_and_without_kid_and_systems() {
        let m = |kid: &str, systems: &str, known: u64, unknown: u64| {
            msg(
                "mp4-encrypted",
                vec![
                    ("track", ParamValue::UInt(1)),
                    ("scheme", ParamValue::Text("cenc".to_owned())),
                    ("kid", ParamValue::Text(kid.to_owned())),
                    ("kid_known", ParamValue::UInt(u64::from(!kid.is_empty()))),
                    ("systems", ParamValue::Text(systems.to_owned())),
                    ("known_systems", ParamValue::UInt(known)),
                    ("unknown_systems", ParamValue::UInt(unknown)),
                    ("part", ParamValue::Text("all".to_owned())),
                ],
            )
        };
        let full = m("00ff", "Widevine, PlayReady", 2, 1);
        let bare = m("", "", 0, 0);
        for (lang, kid, none, unknown) in [
            (
                Locale::Fr,
                "sans KID par défaut",
                "aucun système DRM",
                "1 système(s) inconnu(s)",
            ),
            (
                Locale::En,
                "no default KID",
                "no DRM system",
                "1 unknown system(s)",
            ),
        ] {
            let r = Renderer::new(lang);
            let f = r.render(&full);
            assert!(!f.contains(kid) && f.contains("00ff"), "{f}");
            assert!(
                f.contains("Widevine, PlayReady") && f.contains(unknown),
                "{f}"
            );
            let b = r.render(&bare);
            assert!(b.contains(kid) && b.contains(none), "{b}");
            assert!(!b.contains("inconnu") && !b.contains("unknown"), "{b}");
            for t in [&f, &b] {
                assert!(
                    !t.contains("{$") && !t.contains(", .") && !t.contains("  "),
                    "{t}"
                );
            }
        }
    }

    /// `mp4-encrypted` : une piste chiffrée n'est pas lue du tout (`all`), une piste en clair que
    /// chiffre un nouvel init ne l'est pas pour cette partie seulement (`part`), et
    /// `mp4-init-change-track` (`encrypted`) ne dit rien des images d'un init en clair qui revient.
    #[test]
    fn encrypted_texts_tell_the_whole_track_from_a_part() {
        let part = |p: &str| {
            msg(
                "mp4-encrypted",
                vec![
                    ("track", ParamValue::UInt(1)),
                    ("scheme", ParamValue::Text("cenc".to_owned())),
                    ("kid", ParamValue::Text(String::new())),
                    ("kid_known", ParamValue::UInt(0)),
                    ("systems", ParamValue::Text(String::new())),
                    ("known_systems", ParamValue::UInt(0)),
                    ("unknown_systems", ParamValue::UInt(0)),
                    ("part", ParamValue::Text(p.to_owned())),
                ],
            )
        };
        let change = msg(
            "mp4-init-change-track",
            vec![
                ("track", ParamValue::UInt(1)),
                ("reason", ParamValue::Text("encrypted".to_owned())),
                ("limit", ParamValue::UInt(0)),
            ],
        );
        for (lang, all, some, images) in [
            (
                Locale::Fr,
                "la piste entière",
                "la partie chiffrée",
                "celles de la partie chiffrée ne sont pas indexées",
            ),
            (
                Locale::En,
                "the whole track",
                "the encrypted part",
                "those of the encrypted part are not indexed",
            ),
        ] {
            let r = Renderer::new(lang);
            let (a, p, c) = (
                r.render(&part("all")),
                r.render(&part("part")),
                r.render(&change),
            );
            assert!(a.contains(all) && !a.contains(some), "{a}");
            assert!(p.contains(some) && !p.contains(all), "{p}");
            assert!(c.contains(images), "{c}");
        }
    }

    #[test]
    fn missing_ids_and_variables_fall_back_visibly() {
        let r = Renderer::new(Locale::Fr);
        assert_eq!(
            r.render(&msg("absent-du-catalogue", Vec::new())),
            "absent-du-catalogue"
        );
        let text = r.render(&msg("ts-cc-gap", vec![("pid", ParamValue::Pid(17))]));
        assert!(
            text.contains("17") && text.contains("{$expected}"),
            "{text}"
        );
        let text = r.render(&msg(
            "settings-clamped",
            vec![
                ("key", ParamValue::Text("video.jump_gops".to_owned())),
                ("value", ParamValue::Text("9".to_owned())),
            ],
        ));
        assert!(
            text.contains("video.jump_gops") && !text.contains('\u{2068}'),
            "{text}"
        );
    }

    #[test]
    fn stored_messages_render_like_their_reference() {
        let r = Renderer::new(Locale::En);
        let stored = StoredMessage {
            seq: 0,
            run: 0,
            id: "ts-cc-gap".to_owned(),
            severity: Severity::Error,
            family: Family::Transport,
            sub_family: "cc".to_owned(),
            offset: None,
            pid: Some(256),
            decode_idx: None,
            params: vec![
                ("pid".to_owned(), Param::Pid(256)),
                ("expected".to_owned(), Param::UInt(3)),
                ("got".to_owned(), Param::Int(5)),
            ],
            packet: None,
            program: None,
            arrival: None,
            cause: None,
            arrival_source: None,
            track: None,
        };
        let reference = msg(
            "ts-cc-gap",
            vec![
                ("pid", ParamValue::Pid(256)),
                ("expected", ParamValue::UInt(3)),
                ("got", ParamValue::Int(5)),
            ],
        );
        assert_eq!(TextRenderer::render(&r, &stored), r.render(&reference));
    }
}
