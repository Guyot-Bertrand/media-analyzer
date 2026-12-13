// Dépend de react-resizable-panels 4 : groupes marqués `data-group` (flex-direction `column` si
// verticaux), panneaux `data-panel` dont la taille est le `flex-grow`, mesures par
// getBoundingClientRect / offsetWidth / offsetHeight (contrat vérifié par les tests de AppShell).
// Géométrie simulée des panneaux redimensionnables pour jsdom (qui ne calcule aucune mise en
// page) : un groupe mesure `width` × `height`, un panneau la part de son groupe donnée par son
// `flex-grow`. Sans elle, la bibliothèque des panneaux diffère toute disposition imposée.

interface Saved {
  rect: PropertyDescriptor | undefined;
  width: PropertyDescriptor | undefined;
  height: PropertyDescriptor | undefined;
}

/** Installe la géométrie ; rend la fonction qui remet celle de jsdom. */
export function installPanelGeometry(width = 1000, height = 600): () => void {
  const proto = HTMLElement.prototype;
  const saved: Saved = {
    rect: Object.getOwnPropertyDescriptor(proto, "getBoundingClientRect"),
    width: Object.getOwnPropertyDescriptor(proto, "offsetWidth"),
    height: Object.getOwnPropertyDescriptor(proto, "offsetHeight"),
  };
  const size = (el: HTMLElement, horizontal: boolean): number => {
    const axis = horizontal ? width : height;
    if (el.hasAttribute("data-group")) return axis;
    if (!el.hasAttribute("data-panel")) return 0;
    const row = el.parentElement?.style.flexDirection !== "column";
    // Un panneau ne se mesure que le long de son groupe ; en travers, il en prend toute la taille.
    return row === horizontal ? parseFloat(el.style.flexGrow || "0") * axis : axis;
  };
  Object.defineProperty(proto, "getBoundingClientRect", {
    configurable: true,
    value(this: HTMLElement): DOMRect {
      const w = size(this, true);
      const h = size(this, false);
      return { x: 0, y: 0, top: 0, left: 0, width: w, height: h, right: w, bottom: h, toJSON: () => ({}) };
    },
  });
  Object.defineProperty(proto, "offsetWidth", {
    configurable: true,
    get(this: HTMLElement) {
      return size(this, true);
    },
  });
  Object.defineProperty(proto, "offsetHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return size(this, false);
    },
  });
  return () => {
    for (const [key, desc] of [
      ["getBoundingClientRect", saved.rect],
      ["offsetWidth", saved.width],
      ["offsetHeight", saved.height],
    ] as const) {
      if (desc === undefined) Reflect.deleteProperty(proto, key);
      else Object.defineProperty(proto, key, desc);
    }
  };
}
