// Fiche d'une entrée keycloak.yaml : six blocs fixes TOUJOURS visibles (aucun repli), contenu en pastilles / valeurs monospace.
// Les longues listes sont tronquées avec « +N autres » (le détail complet reste dans la bascule « Diff brut »).
import { Fingerprint, Globe, KeyRound, Settings2, Shapes, Users, type LucideIcon } from "lucide-react";

export interface ChampFiche { cle?: string; valeur: string }
export interface EntreeFiche { id: string; realm: string; client_id: string; nom?: string; profil?: string; sections: { cle: string; texte: string }[] }

const MAX = 6;
/** Aplatit un fragment YAML (lignes indentées) en champs clé / valeur ; les éléments de liste héritent de la clé parente. */
export function champs(texte: string): ChampFiche[] {
  const sortie: ChampFiche[] = []; let groupe: string | undefined;
  for (const brut of texte.split("\n")) {
    const l = brut.trim(); if (!l) continue;
    const item = l.startsWith("- ") ? l.slice(2).trim() : null;
    const src = item ?? l;
    const m = src.match(/^([A-Za-z0-9_.-]+):\s*(.*)$/);
    if (m && m[2] === "") { groupe = m[1]; continue; }
    if (m) { sortie.push({ cle: item !== null && groupe ? `${groupe}` : m[1], valeur: item !== null && groupe ? src : m[2].replace(/^['"]|['"]$/g, "") }); continue; }
    sortie.push({ cle: groupe, valeur: src.replace(/^['"]|['"]$/g, "") });
  }
  return sortie;
}

const BLOCS: { id: string; titre: string; Icone: LucideIcon; ton: string; cles: string[]; vide: string }[] = [
  { id: "identite", titre: "Identité", Icone: Fingerprint, ton: "primary", cles: [], vide: "" },
  { id: "acces", titre: "Accès et flux", Icone: KeyRound, ton: "info", cles: ["profil"], vide: "Profil non déduit" },
  { id: "urls", titre: "Redirections", Icone: Globe, ton: "secondary", cles: ["urls"], vide: "Aucune URL reprise" },
  { id: "roles", titre: "Rôles", Icone: Users, ton: "neutre", cles: ["roles"], vide: "Aucun rôle repris" },
  { id: "mappers", titre: "Mappers", Icone: Shapes, ton: "info", cles: ["mappers"], vide: "Aucun mapper repris" },
  { id: "avance", titre: "Configuration avancée", Icone: Settings2, ton: "neutre", cles: ["representation", "nom"], vide: "Rien de plus à reprendre" },
];

export default function FicheEntree({ e, seulement }: { e: EntreeFiche; seulement?: string[] }) {
  return (
    <div className="keycloak-fiche" data-testid="entree-ajoutee">
      {BLOCS.filter((b) => !seulement || seulement.includes(b.id)).map((b) => {
        const valeurs: ChampFiche[] = b.id === "identite"
          ? [{ cle: "client", valeur: e.client_id }, { cle: "realm", valeur: e.realm }, { cle: "mode", valeur: "observe" }]
          : b.cles.flatMap((c) => { const s = e.sections.find((x) => x.cle === c); return s ? champs(s.texte) : []; });
        const visibles = valeurs.slice(0, MAX), reste = valeurs.length - visibles.length;
        return (
          <section key={b.id} className="keycloak-fiche-bloc" aria-label={b.titre} data-testid={`fiche-${b.id}`}>
            <h4><span className="keycloak-pastille keycloak-fiche-icone" data-ton={b.ton} aria-hidden><b.Icone size={14} /></span>{b.titre}{valeurs.length > 0 && b.id !== "identite" && <span className="badge badge-sm badge-ghost ml-auto">{valeurs.length}</span>}</h4>
            {valeurs.length === 0
              ? <p className="text-xs text-base-content/60">{b.vide}</p>
              : <ul className="flex flex-wrap gap-1.5">
                  {visibles.map((v, i) => <li key={i} className="keycloak-valeur">{v.cle && <span className="text-base-content/60">{v.cle}</span>}<span className="font-mono">{v.valeur}</span></li>)}
                  {reste > 0 && <li className="keycloak-valeur" title="Voir « Diff brut » pour la liste complète">+{reste} autres</li>}
                </ul>}
          </section>
        );
      })}
    </div>
  );
}
