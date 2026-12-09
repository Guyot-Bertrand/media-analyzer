//! Rendu Fluent côté moteur : texte de la recherche plein texte du rapport (index de la base,
//! `ma_store::TextRenderer`) et, plus tard, des exports texte (Tâche 19).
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

const FR: &str = include_str!("../../../locales/fr/engine.ftl");
const EN: &str = include_str!("../../../locales/en/engine.ftl");

/// Rendu des messages dans une langue.
pub(crate) struct Renderer {
    bundle: FluentBundle<FluentResource>,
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
        // Un catalogue mal formé garde ses entrées lisibles (vérifié par `catalog_is_complete`).
        let resource = FluentResource::try_new(source.to_owned()).unwrap_or_else(|(r, _)| r);
        // Doublons ignorés : la première entrée reste.
        let _ = bundle.add_resource(resource);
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
            "Rupture du compteur de continuité sur le PID 256 : attendu 3, reçu 5."
        );
        assert_eq!(
            Renderer::new(Locale::En).render(&m),
            "Continuity counter break on PID 256: expected 3, got 5."
        );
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
