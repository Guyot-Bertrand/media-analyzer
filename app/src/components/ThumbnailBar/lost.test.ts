import type { CountDoubtName, FrameItem, LostPicture, LostWhyName } from "@contract";
import { describe, expect, test } from "vitest";
import { makeBundles } from "../../i18n/bundles";
import { translate } from "../../i18n/I18nProvider";
import { covers } from "../../test/covers";
import { syntheticFrameItem } from "../../test/fixtures/syntheticNav";
import { degradedDetail, isDegraded, lostDetail, lostLabel, type Translate } from "./lost";

const plain = (s: string): string => s.replace(/[\u00a0\u202f]/g, " ");
const tr = (lang: "fr" | "en"): Translate => {
  const bundles = makeBundles(lang);
  return (id, args) => translate(bundles, id, args);
};
const fr = tr("fr");
const en = tr("en");

const WHYS: Record<LostWhyName, true> = { slice_start: true, pes_start: true, nothing: true, capture_start: true, before_pmt: true };
const DOUBTS: Record<CountDoubtName, true> = { clock_break: true, variable_rate: true, unequal_durations: true, several_losses: true };
const whys = Object.keys(WHYS) as LostWhyName[];
const doubts = Object.keys(DOUBTS) as CountDoubtName[];

const one = (why: LostWhyName, packets_min?: number): LostPicture => ({ why, count: { type: "one" }, ...(packets_min === undefined ? {} : { packets_min }) });
/** Image perdue 9 : octet 169 764, paquet 903. */
const item = (lost: LostPicture, over: Partial<FrameItem> = {}): FrameItem & { lost: LostPicture } => ({
  ...syntheticFrameItem(9, { picture: "UNKNOWN", damaged: true, decodable: false, ...over }),
  lost,
});
const detail = (i: FrameItem & { lost: LostPicture }): string[] => lostDetail(fr, i).map(plain);

describe("lost pictures", () => {
  test("label_for_each_case", () => {
    covers("LOST.UI.01");
    const cases: [LostPicture, string, string][] = [
      [one("slice_start"), "Début perdu", "Start lost"],
      [one("pes_start"), "Début perdu", "Start lost"],
      [one("before_pmt"), "Début non lu", "Start not read"],
      [one("capture_start"), "Tronquée au début du fichier", "Cut at start of file"],
      [one("nothing"), "Perdue", "Lost"],
      [{ why: "nothing", count: { type: "about", pictures: 1500 } }, "Environ 1 500 images perdues", "About 1,500 pictures lost"],
      [{ why: "nothing", count: { type: "about", pictures: 1 } }, "Environ 1 image perdue", "About 1 picture lost"],
      // Fin reçue de la dernière image d'une perte non dénombrée : la case dit la perte, pas la fin.
      ...doubts.map((why): [LostPicture, string, string] => [
        { why: "pes_start", count: { type: "unknown", why } },
        "Perte, nombre d'images inconnu",
        "Loss, unknown number of pictures",
      ]),
    ];
    for (const [lost, french, english] of cases) {
      expect(plain(lostLabel(fr, lost))).toBe(french);
      expect(plain(lostLabel(en, lost))).toBe(english);
    }
  });

  test("detail_says_estimated_or_unknown", () => {
    covers("LOST.UI.01");
    const estimated = detail(item(one("nothing", 15), { size: 0, pts_estimated: true, pts: 432_000 }));
    expect(estimated.slice(1)).toEqual(["Aucun octet reçu", "Position : 169 764 o · Paquet n° 903", "Au moins 15 paquets perdus", "PTS 432 000 (estimé)"]);
    expect(estimated[0]).toContain("entièrement perdue");
    // `pts_estimated` est vrai aussi d'un PTS inconnu : « inconnu » l'emporte.
    const unknown = detail(item(one("pes_start"), { size: 1, pts: null, pts_estimated: true, pts_unknown: true }));
    expect(unknown.slice(1)).toEqual(["1 octet reçu", "Position : 169 764 o · Paquet n° 903", "Nombre de paquets perdus inconnu", "PTS inconnu"]);
    // PTS lu : dit tel quel ; un seul paquet au singulier.
    expect(detail(item(one("slice_start", 1))).slice(-2)).toEqual(["Au moins 1 paquet perdu", "PTS 145 800"]);
    // Sans paquets (hors TS) : la position seule.
    expect(detail(item(one("nothing", 2), { packet: null }))[2]).toBe("Position : 169 764 o");
  });

  test("a start before the file or the pmt is not said to be lost packets", () => {
    covers("LOST.UI.01");
    for (const why of ["capture_start", "before_pmt"] as const) {
      const d = detail(item(one(why), { pts: null, pts_unknown: true })).join("\n");
      expect(d, why).not.toMatch(/perdu/);
      expect(d, why).toContain("PTS inconnu");
    }
    // Un nombre établi est dit, quelle que soit la raison.
    expect(detail(item(one("before_pmt", 3)))).toContain("Au moins 3 paquets perdus");
  });

  test("an approximate or unknown count says the next numbers are approximate", () => {
    covers("LOST.UI.01", "LOST.PIC.03");
    const last = "Les numéros des images suivantes sont approximatifs.";
    const about = detail(item({ why: "nothing", count: { type: "about", pictures: 1500 } }));
    expect(about[0]).toContain("environ 1 500 images");
    expect(about.at(-1)).toBe(last);
    expect(detail(item({ why: "nothing", count: { type: "about", pictures: 1 } }))[0]).toContain("environ 1 image manque ici");
    // À cadence non établie, la perte est sûre, pas la perte d'une image.
    expect(detail(item({ why: "nothing", count: { type: "unknown", why: "variable_rate" } }))[0]).not.toMatch(/images? (ont|a) été perdue/);
    // Chaque doute donne sa propre raison.
    const reasons = doubts.map((why) => detail(item({ why: "nothing", count: { type: "unknown", why } })));
    expect(new Set(reasons.map((d) => d[0])).size).toBe(doubts.length);
    for (const d of reasons) expect(d.at(-1)).toBe(last);
    expect(detail(item(one("nothing")))).not.toContain(last);
  });

  test("degraded rests on its own loss, else on a possible dependency", () => {
    covers("LOST.UI.02");
    const from = (lost: boolean) => ({ degraded_by: { pres_idx: 1450, decode_idx: 1451, lost } });
    const say = (over: Partial<FrameItem>): string | null => {
      const d = degradedDetail(fr, syntheticFrameItem(9, over));
      return d === null ? null : plain(d);
    };
    expect(say({})).toBeNull();
    expect(say(from(true))).toBe("Peut dépendre de l'image 1 450, dont le début manque");
    expect(say(from(false))).toBe("Peut dépendre de l'image 1 450, abîmée");
    expect(say({ absent_segment: true })).toBe("Peut dépendre d'images d'un segment absent");
    expect(isDegraded(syntheticFrameItem(9, { absent_segment: true }))).toBe(true);
    expect(say({ damaged: true, absent_segment: true })).toContain("Des octets de cette image ont été perdus");
    // Ses propres octets perdus, d'abord.
    expect(say({ damaged: true, ...from(true) })).toContain("Des octets de cette image ont été perdus");
    expect(isDegraded(syntheticFrameItem(9))).toBe(false);
    expect(isDegraded(syntheticFrameItem(9, from(true)))).toBe(true);
    expect(isDegraded(syntheticFrameItem(9, { damaged: true }))).toBe(true);
    expect(isDegraded(item(one("nothing")))).toBe(false);
  });

  test("both_locales_have_every_label", () => {
    covers("LOST.UI.01");
    const all: LostPicture[] = [
      ...whys.map((w) => one(w)),
      { why: "nothing", count: { type: "about", pictures: 12 } },
      ...doubts.map((why): LostPicture => ({ why: "nothing", count: { type: "unknown", why } })),
    ];
    for (const lost of all) {
      for (const texts of [(t: Translate) => [lostLabel(t, lost)], (t: Translate) => lostDetail(t, item(lost))]) {
        const [a, b] = [texts(fr), texts(en)];
        expect(a.length).toBe(b.length);
        for (const s of [...a, ...b]) {
          expect(s.trim()).not.toBe("");
          // Ni identifiant Fluent, ni variable absente, ni code du contrat.
          expect(s).not.toMatch(/^[a-z]+(-[a-z]+)+$|\{|_/);
        }
        expect(a[0]).not.toBe(b[0]);
      }
    }
  });
});
