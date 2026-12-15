// Limites connues de `strip_comments` (comportement fixé par le test) : regex et texte JSX.
const re = /https?:\/\//; const missed1 = "#111";
const re2 = /a//; const missed2 = "#222";
const el = <p>voir http://exemple et #333</p>;
const el2 = <p>chemin /* ouvert</p>;
const missed3 = "#444"; */
const seen = "#0f0"; // la ligne 6 a refermé le commentaire ouvert ligne 5 : cette ligne est vue
