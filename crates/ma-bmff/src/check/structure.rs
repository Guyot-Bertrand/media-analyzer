//! Structure (MP4.CHECK.02) : boîtes obligatoires, boîtes uniques, versions et drapeaux connus.
//!
//! Boîtes obligatoires : `ftyp` (sauf MOV : `wide` au premier niveau, ou `hdlr` de type de
//! composant `mhlr`), `moov` (sauf fragment seul : un `moof` au premier niveau), `mvhd`, `trak`,
//! puis dans chaque piste `tkhd`, `mdia` › `mdhd`, `hdlr`, `minf` › `stbl` › `stsd`, `stts`,
//! `stsc`, `stsz`|`stz2`, `stco`|`co64`. Dans un film fragmenté (`mvex`), les tables
//! d'échantillons (`stts`, `stsc`, `stsz`, `stco`) peuvent manquer (piste vide, échantillons dans
//! les fragments). Une boîte dont le parent manque n'est pas signalée (un message par manque).

use ma_core::{Param, Severity};

use super::{Ctx, below, kind_text};
use crate::cursor::read_head;
use crate::finding::SubFamily;
use crate::header::FourCc;
use crate::messages::{
    MP4_BOX_DUPLICATE, MP4_BOX_FLAGS_UNKNOWN, MP4_BOX_LIMIT, MP4_BOX_MISSING,
    MP4_BOX_VERSION_UNKNOWN,
};
use crate::movie::Track;
use crate::path::BoxPath;
use crate::sample_entry::child;
use crate::source::ReadError;
use crate::tree::BoxState;

/// Valeur du paramètre `parent` d'une boîte absente du premier niveau (jamais un chemin : un
/// chemin compte au moins quatre caractères).
const TOP: &str = "top";

/// Règles d'un conteneur : boîtes obligatoires (une au moins de chaque groupe) et boîtes
/// uniques (au plus une de chaque groupe).
struct Rules {
    mandatory: &'static [&'static [FourCc]],
    unique: &'static [&'static [FourCc]],
}

const MOOV: Rules = Rules {
    mandatory: &[&[*b"mvhd"], &[*b"trak"]],
    unique: &[&[*b"mvhd"], &[*b"mvex"]],
};
const TRAK: Rules = Rules {
    mandatory: &[&[*b"tkhd"], &[*b"mdia"]],
    unique: &[&[*b"tkhd"], &[*b"mdia"], &[*b"edts"]],
};
const EDTS: Rules = Rules {
    mandatory: &[],
    unique: &[&[*b"elst"]],
};
const MDIA: Rules = Rules {
    mandatory: &[&[*b"mdhd"], &[*b"hdlr"], &[*b"minf"]],
    unique: &[&[*b"mdhd"], &[*b"hdlr"], &[*b"minf"]],
};
const MINF: Rules = Rules {
    mandatory: &[&[*b"stbl"]],
    unique: &[&[*b"stbl"]],
};
const STBL: Rules = Rules {
    mandatory: &[
        &[*b"stsd"],
        &[*b"stts"],
        &[*b"stsc"],
        &[*b"stsz", *b"stz2"],
        &[*b"stco", *b"co64"],
    ],
    unique: &[
        &[*b"stsd"],
        &[*b"stts"],
        &[*b"ctts"],
        &[*b"stss"],
        &[*b"stsc"],
        &[*b"stsz", *b"stz2"],
        &[*b"stco", *b"co64"],
    ],
};
/// Tables qu'un film fragmenté peut omettre.
const FRAGMENTED_OPTIONAL: [FourCc; 6] =
    [*b"stts", *b"stsc", *b"stsz", *b"stz2", *b"stco", *b"co64"];
const MVEX: Rules = Rules {
    mandatory: &[],
    unique: &[&[*b"mehd"]],
};

/// Versions connues (la plus grande) et drapeaux définis des boîtes complètes contrôlées.
const VERSIONS: [(FourCc, u8, u32); 16] = [
    (*b"mvhd", 1, 0),
    (*b"tkhd", 1, 0xF),
    (*b"mdhd", 1, 0),
    (*b"hdlr", 0, 0),
    (*b"elst", 1, 0),
    (*b"stsd", 1, 0),
    (*b"stts", 0, 0),
    (*b"ctts", 1, 0),
    (*b"stss", 0, 0),
    (*b"stsc", 0, 0),
    (*b"stsz", 0, 0),
    (*b"stz2", 0, 0),
    (*b"stco", 0, 0),
    (*b"co64", 0, 0),
    (*b"mehd", 1, 0),
    (*b"trex", 0, 0),
];

pub(super) fn check(cx: &mut Ctx<'_>) -> Result<(), ReadError> {
    let tree = cx.tree;
    // Limite de l'analyseur atteinte : des boîtes n'ont pas été lues, aucune n'est dite absente.
    let limited = tree.findings.iter().any(|f| f.def.id == MP4_BOX_LIMIT.id);
    // Rangs des seuls `ftyp` et `moov` (temps linéaire quel que soit le nombre de types).
    let mut ranks: Vec<(FourCc, u32)> = Vec::new();
    let (mut has_ftyp, mut moov, mut has_moof, mut wide) = (false, None, false, false);
    let mut dups = Dups::default();
    for (i, &n) in tree.roots.iter().enumerate() {
        if i % 4096 == 4095 {
            cx.cancelled()?;
        }
        let kind = tree.nodes[n as usize].header.kind;
        match &kind {
            b"ftyp" => has_ftyp = true,
            b"moov" => {
                moov.get_or_insert(n);
            }
            b"moof" => has_moof = true,
            b"wide" => wide = true,
            _ => {}
        }
        if !matches!(&kind, b"ftyp" | b"moov") {
            continue;
        }
        let rank = next_rank(&mut ranks, kind);
        if rank > 0 {
            dups.add(usize::from(&kind == b"moov"), || {
                (cx.offset(n), BoxPath(vec![(kind, rank)]), kind)
            });
        }
    }
    dups.emit(cx);
    if limited || tree.roots.is_empty() {
        if let Some(m) = moov {
            visit_moov(cx, m, true)?;
        }
        return Ok(());
    }
    // `moov` absent : `ftyp` + `mdat` sans `moof` ; avec un `moof`, c'est un fragment seul.
    if moov.is_none() && !has_moof {
        missing_top(cx, *b"moov");
    }
    if let Some(m) = moov {
        if !has_ftyp && !wide && !quicktime_handler(cx)? {
            missing_top(cx, *b"ftyp");
        }
        visit_moov(cx, m, false)?;
    }
    Ok(())
}

fn missing_top(cx: &mut Ctx<'_>, kind: FourCc) {
    cx.push(
        &MP4_BOX_MISSING,
        Severity::Error,
        SubFamily::Structure,
        (0, BoxPath::default()),
        vec![
            ("kind", kind_text(kind)),
            ("parent", Param::Text(TOP.to_owned())),
        ],
    );
}

/// Boîtes en double d'un conteneur, par groupe (rang du groupe) : position du 1er doublon et
/// nombre de boîtes en trop. Un constat par groupe (I2 de la revue T11 : pas un par doublon).
#[derive(Default)]
struct Dups(Vec<(usize, (u64, BoxPath, FourCc), u64)>);

impl Dups {
    fn add(&mut self, group: usize, at: impl FnOnce() -> (u64, BoxPath, FourCc)) {
        if let Some(d) = self.0.iter_mut().find(|d| d.0 == group) {
            d.2 += 1;
        } else {
            self.0.push((group, at(), 1));
        }
    }

    fn emit(self, cx: &mut Ctx<'_>) {
        for (_, (offset, path, kind), count) in self.0 {
            cx.push(
                &MP4_BOX_DUPLICATE,
                Severity::Error,
                SubFamily::Structure,
                (offset, path),
                vec![("kind", kind_text(kind)), ("count", Param::UInt(count))],
            );
        }
    }
}

/// Une piste a un `hdlr` de type de composant `QuickTime` (`mhlr`) : fichier MOV sans `ftyp`.
fn quicktime_handler(cx: &Ctx<'_>) -> Result<bool, ReadError> {
    for t in &cx.movie.tracks {
        cx.cancelled()?;
        if let Some(h) = child(cx.tree, t.node, *b"mdia").and_then(|m| child(cx.tree, m, *b"hdlr"))
        {
            let b = read_head(cx.src, cx.tree, h, 8)?;
            if b.get(4..8) == Some(b"mhlr") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Rang de `kind` parmi les sœurs déjà vues (compte mis à jour).
fn next_rank(ranks: &mut Vec<(FourCc, u32)>, kind: FourCc) -> u32 {
    if let Some(r) = ranks.iter_mut().find(|r| r.0 == kind) {
        r.1 += 1;
        r.1
    } else {
        ranks.push((kind, 0));
        0
    }
}

fn visit_moov(cx: &mut Ctx<'_>, moov: u32, limited: bool) -> Result<(), ReadError> {
    let path = BoxPath(vec![(*b"moov", 0)]);
    let fragmented = child(cx.tree, moov, *b"mvex").is_some();
    container(cx, moov, &path, &MOOV, limited, &[])?;
    if let Some(mvex) = child(cx.tree, moov, *b"mvex") {
        container(cx, mvex, &below(&path, &[*b"mvex"]), &MVEX, limited, &[])?;
    }
    let optional: &[FourCc] = if fragmented {
        &FRAGMENTED_OPTIONAL
    } else {
        &[]
    };
    let tracks = &cx.movie.tracks;
    for t in tracks {
        cx.cancelled()?;
        visit_track(cx, t, limited, optional)?;
    }
    Ok(())
}

fn visit_track(
    cx: &mut Ctx<'_>,
    t: &Track,
    limited: bool,
    optional: &[FourCc],
) -> Result<(), ReadError> {
    let tree = cx.tree;
    container(cx, t.node, &t.path, &TRAK, limited, &[])?;
    if let Some(edts) = child(tree, t.node, *b"edts") {
        container(cx, edts, &below(&t.path, &[*b"edts"]), &EDTS, limited, &[])?;
    }
    let Some(mdia) = child(tree, t.node, *b"mdia") else {
        return Ok(());
    };
    let path = below(&t.path, &[*b"mdia"]);
    container(cx, mdia, &path, &MDIA, limited, &[])?;
    let Some(minf) = child(tree, mdia, *b"minf") else {
        return Ok(());
    };
    let path = below(&path, &[*b"minf"]);
    container(cx, minf, &path, &MINF, limited, &[])?;
    let Some(stbl) = child(tree, minf, *b"stbl") else {
        return Ok(());
    };
    container(
        cx,
        stbl,
        &below(&path, &[*b"stbl"]),
        &STBL,
        limited,
        optional,
    )
}

/// Contrôles des filles directes de `node` (chemin `path`) : uniques, versions et drapeaux, puis
/// obligatoires (sauf limite atteinte, conteneur lu en partie, ou type de `optional`).
fn container(
    cx: &mut Ctx<'_>,
    node: u32,
    path: &BoxPath,
    rules: &Rules,
    limited: bool,
    optional: &[FourCc],
) -> Result<(), ReadError> {
    let tree = cx.tree;
    let mut ranks: Vec<(FourCc, u32)> = Vec::new();
    // Groupes uniques déjà vus (rang dans `rules.unique`).
    let mut seen: Vec<usize> = Vec::new();
    let mut dups = Dups::default();
    for (i, &c) in tree.nodes[node as usize].children.iter().enumerate() {
        if i % 4096 == 4095 {
            cx.cancelled()?;
        }
        let n = &tree.nodes[c as usize];
        let kind = n.header.kind;
        // Types sans règle : ignorés (rangs tenus pour une vingtaine de types au plus, temps
        // linéaire en nombre de filles).
        let has_rule = rules
            .unique
            .iter()
            .chain(rules.mandatory)
            .any(|g| g.contains(&kind))
            || VERSIONS.iter().any(|v| v.0 == kind);
        if !has_rule {
            continue;
        }
        let rank = next_rank(&mut ranks, kind);
        let at = || {
            let mut p = path.clone();
            p.0.push((kind, rank));
            (n.header.offset, p)
        };
        if let Some(g) = rules.unique.iter().position(|g| g.contains(&kind)) {
            if seen.contains(&g) {
                dups.add(g, || {
                    let (o, p) = at();
                    (o, p, kind)
                });
                continue;
            }
            seen.push(g);
        }
        if rank == 0
            && let Some(&(_, max, mask)) = VERSIONS.iter().find(|v| v.0 == kind)
            && !matches!(n.state, BoxState::Invalid { .. })
        {
            let head = read_head(cx.src, tree, c, 4)?;
            if let Some(&[v, f0, f1, f2]) = head.get(..4).and_then(|h| <&[u8; 4]>::try_from(h).ok())
            {
                let flags = u32::from_be_bytes([0, f0, f1, f2]);
                if v > max {
                    cx.push(
                        &MP4_BOX_VERSION_UNKNOWN,
                        Severity::Warning,
                        SubFamily::Structure,
                        at(),
                        vec![
                            ("kind", kind_text(kind)),
                            ("version", Param::UInt(u64::from(v))),
                        ],
                    );
                } else if flags & !mask != 0 {
                    cx.push(
                        &MP4_BOX_FLAGS_UNKNOWN,
                        Severity::Warning,
                        SubFamily::Structure,
                        at(),
                        vec![
                            ("kind", kind_text(kind)),
                            ("flags", Param::UInt(u64::from(flags))),
                        ],
                    );
                }
            }
        }
    }
    dups.emit(cx);
    if limited || tree.nodes[node as usize].state != BoxState::Ok {
        return Ok(());
    }
    for group in rules.mandatory {
        if group.iter().any(|k| optional.contains(k)) {
            continue;
        }
        if !ranks.iter().any(|r| group.contains(&r.0)) {
            cx.push(
                &MP4_BOX_MISSING,
                Severity::Error,
                SubFamily::Structure,
                (cx.offset(node), path.clone()),
                vec![
                    ("kind", kind_text(group[0])),
                    ("parent", Param::Text(path.to_string())),
                ],
            );
        }
    }
    Ok(())
}
