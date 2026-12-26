//! Signalement de la protection déclarée (`DASH.ENC.01`) : schéma, `default_KID` et identifiants
//! des systèmes (UUID seuls ; leur nom vient de `ma_bmff::drm_system` côté `ma-open`).

use std::fmt::Write as _;

use ma_core::{Param, Severity};

use crate::messages::DASH_PROTECTED;
use crate::rules::{Emit, text};
use crate::{ContentProtection, Pos};

/// UUID d'un système DRM (`9a04f079-9840-4286-ab92-e65be0885f95`, préfixe `urn:uuid:` admis,
/// casse et tirets indifférents).
#[must_use]
pub fn drm_system_of_uuid(s: &str) -> Option<[u8; 16]> {
    let s = s.trim();
    let s = s
        .get(..9)
        .filter(|p| p.eq_ignore_ascii_case("urn:uuid:"))
        .map_or(s, |_| &s[9..]);
    crate::parse::uuid(s)
}

/// Forme texte d'un UUID (`9a04f079-9840-4286-ab92-e65be0885f95`).
#[must_use]
pub fn hex_uuid(b: &[u8; 16]) -> String {
    let h: String = b.iter().fold(String::with_capacity(32), |mut acc, x| {
        let _ = write!(acc, "{x:02x}");
        acc
    });
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

/// Un `dash-protected` pour l'élément `pos` s'il porte au moins un `ContentProtection`.
pub(crate) fn signal(pos: &Pos, cps: &[ContentProtection], emit: &mut Emit<'_>) {
    if cps.is_empty() {
        return;
    }
    let main = cps
        .iter()
        .find(|c| {
            c.scheme
                .eq_ignore_ascii_case("urn:mpeg:dash:mp4protection:2011")
        })
        .unwrap_or(&cps[0]);
    let scheme = main.scheme.clone();
    let value = main.value.clone().unwrap_or_else(|| "none".to_owned());
    let kids = cps.iter().map(|c| &c.default_kids).find(|k| !k.is_empty());
    let kid = kids.map_or_else(
        || "none".to_owned(),
        |k| k.iter().map(hex_uuid).collect::<Vec<_>>().join(","),
    );
    let mut systems: Vec<String> = Vec::new();
    for c in cps {
        for id in c.system_id.iter().chain(&c.pssh_system_ids) {
            let s = hex_uuid(id);
            if !systems.contains(&s) {
                systems.push(s);
            }
        }
    }
    let systems = if systems.is_empty() {
        "none".to_owned()
    } else {
        systems.join(",")
    };
    emit(
        pos,
        &DASH_PROTECTED,
        Severity::Warning,
        vec![
            ("scheme", text(&scheme)),
            ("value", text(&value)),
            ("kid", text(&kid)),
            ("systems", Param::Text(systems)),
        ],
    );
}
