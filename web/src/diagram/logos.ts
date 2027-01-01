/**
 * Noms d'icône selfh.st à essayer pour un nom de stack ou de conteneur (`paperless` → `paperless-ngx`). Les **données** de la règle (alias,
 * motifs, noms génériques) ont une source unique côté serveur (`rust/domain/src/keycloak/icone_selfhst.rs`, servies par `GET /api/icones`,
 * champ `regle`) ; ce fichier n'en garde que l'algorithme, aligné avec `noms_candidats` (Rust).
 */

export interface RegleIcones {
  cdn: string;
  alias: [string, string][];
  motifs: { prefixe: boolean; motif: string; icone: string }[];
  generiques: string[];
}

let regle: RegleIcones | null = null;
export const setRegleIcones = (r: RegleIcones | undefined) => { if (r) regle = r; };
export const regleIcones = () => regle;

/** Noms d'icône à essayer pour un nom de stack ou de conteneur : correspondance connue d'abord, puis le nom lui-même. */
export function iconNamesFor(name: string): string[] {
  const n = name.toLowerCase().split("/").pop() ?? "";
  const known = regle?.alias.find(([a]) => a === n)?.[1] ?? regle?.motifs.find((m) => (m.prefixe ? n.startsWith(m.motif) : n.includes(m.motif)))?.icone;
  return known ? [known, n] : [n];
}
