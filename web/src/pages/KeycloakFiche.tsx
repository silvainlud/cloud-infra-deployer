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

export interface RoleVue { nom: string; description?: string; agreges: string[]; attributs: number }
/** Rôles d'une section `roles:` (formes simple et détaillée mélangées) : nom, description et rôles agrégés (« realm : x », « client / rôle »). */
export function rolesVue(texte: string): RoleVue[] {
  const roles: RoleVue[] = []; let courant: RoleVue | undefined; let indentRole = 0; let enAgrege = false; let enAttributs = false; let agr: Record<string, string> | undefined;
  const fin = () => { if (agr) { courant?.agreges.push(agr.realm ? `realm : ${agr.realm}` : `${agr.client} / ${agr.role ?? "?"}`); agr = undefined; } };
  const net = (v: string) => v.trim().replace(/^['"]|['"]$/g, "");
  for (const brut of texte.split("\n")) {
    if (!brut.trim()) continue;
    const l = brut.trim(); const indent = brut.length - brut.trimStart().length;
    if (/^roles:|^client:|^supprimer_orphelins:/.test(l)) { continue; }
    if (l.startsWith("- ")) {
      const corps = l.slice(2).trim();
      if (!courant || indent <= indentRole) {
        fin(); enAgrege = false; enAttributs = false;
        const m = corps.match(/^nom:\s*(.*)$/);
        courant = { nom: net(m ? m[1] : corps), agreges: [], attributs: 0 }; indentRole = indent; roles.push(courant); continue;
      }
      if (enAgrege) {
        fin(); const m = corps.match(/^([a-z]+):\s*(.*)$/);
        if (m) { agr = { [m[1]]: net(m[2]) }; if (m[1] === "realm") fin(); } else courant.agreges.push(net(corps));
      } else if (enAttributs) { /* valeurs d'attribut : comptées à la clé */ }
      continue;
    }
    const m = l.match(/^([A-Za-z_]+):\s*(.*)$/);
    if (!m || !courant) continue;
    if (m[1] === "description") { fin(); enAgrege = false; enAttributs = false; courant.description = net(m[2]); }
    else if (m[1] === "agrege") { fin(); enAgrege = true; enAttributs = false; }
    else if (m[1] === "attributs") { fin(); enAgrege = false; enAttributs = true; }
    else if (enAgrege && agr) { agr[m[1]] = net(m[2]); fin(); }
    else if (enAttributs) courant.attributs += 1;
  }
  fin();
  return roles;
}

const BLOCS: { id: string; titre: string; Icone: LucideIcon; ton: string; cles: string[]; vide: string }[] = [
  { id: "identite", titre: "Identité", Icone: Fingerprint, ton: "primary", cles: [], vide: "" },
  { id: "acces", titre: "Accès et flux", Icone: KeyRound, ton: "info", cles: ["profil"], vide: "Profil non déduit" },
  { id: "urls", titre: "Redirections", Icone: Globe, ton: "secondary", cles: ["urls"], vide: "Aucune URL reprise" },
  { id: "roles", titre: "Rôles", Icone: Users, ton: "neutre", cles: ["roles"], vide: "Aucun rôle repris" },
  { id: "compte", titre: "Compte de service", Icone: KeyRound, ton: "info", cles: ["roles_compte_service"], vide: "Aucun rôle de compte de service" },
  { id: "mappers", titre: "Mappers", Icone: Shapes, ton: "info", cles: ["mappers"], vide: "Aucun mapper repris" },
  { id: "avance", titre: "Configuration avancée", Icone: Settings2, ton: "neutre", cles: ["representation", "nom"], vide: "Rien de plus à reprendre" },
];

/** Rôles : une pastille par rôle, sa description dessous, puis ses rôles agrégés en pastilles (aucun tableau). */
export function RolesListe({ texte }: { texte: string }) {
  const roles = rolesVue(texte);
  return (
    <ul className="space-y-2" data-testid="roles-liste">
      {roles.map((r) => (
        <li key={r.nom} className="space-y-1" data-testid={`role-${r.nom}`}>
          <span className="keycloak-valeur"><span className="text-base-content/60">rôle</span><span className="font-mono">{r.nom}</span></span>
          {r.description && <p className="text-xs text-base-content/70 pl-1" data-testid="role-description">{r.description}</p>}
          {r.agreges.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5 pl-1" data-testid="role-agreges"><span className="text-xs text-base-content/60">agrège</span>
              {r.agreges.map((a) => <span key={a} className="keycloak-valeur"><span className="font-mono">{a}</span></span>)}
            </div>
          )}
        </li>
      ))}
    </ul>
  );
}

const CLIENTS_INTEGRES = ["realm-management", "broker", "account", "account-console", "admin-cli", "security-admin-console"];
export interface RoleCompteVue { portee: "realm" | "client"; client?: string; nom: string; documentaire: boolean }
/** Rôles du compte de service (`roles_compte_service:`) : realm et clients intégrés = documentaires (jamais synchronisés). */
export function rolesCompteVue(texte: string): RoleCompteVue[] {
  const out: RoleCompteVue[] = []; let courant: Record<string, string> = {};
  const net = (v: string) => v.trim().replace(/^['"]|['"]$/g, "");
  const clore = () => {
    if (courant.realm) out.push({ portee: "realm", nom: courant.realm, documentaire: true });
    else if (courant.client && courant.role) out.push({ portee: "client", client: courant.client, nom: courant.role, documentaire: CLIENTS_INTEGRES.includes(courant.client) });
    courant = {};
  };
  for (const brut of texte.split("\n")) {
    let l = brut.trim(); if (!l || l.startsWith("roles_compte_service:")) continue;
    if (l.startsWith("- ")) { clore(); l = l.slice(2).trim(); const simple = l.match(/^([^:\s/]+)\/(.+)$/); if (simple) { courant = { client: net(simple[1]), role: net(simple[2]) }; continue; } }
    const m = l.match(/^([a-z]+):\s*(.*)$/); if (m) courant[m[1]] = net(m[2]);
  }
  clore();
  return out;
}
export function RolesCompteService({ texte }: { texte: string }) {
  const roles = rolesCompteVue(texte);
  return (
    <ul className="space-y-1.5" data-testid="roles-compte-service">
      {roles.map((r, i) => (
        <li key={i} className="flex flex-wrap items-center gap-1.5" data-testid={`role-compte-${r.portee}`}>
          <span className="keycloak-valeur"><span className="text-base-content/60">{r.portee === "realm" ? "realm" : r.client}</span><span className="font-mono">{r.nom}</span></span>
          {r.documentaire && <span className="badge badge-sm badge-ghost" data-testid="hors-deployer" title="Présent à titre documentaire : jamais synchronisé, jamais écrit par le deployer">hors deployer (lecture seule)</span>}
        </li>
      ))}
    </ul>
  );
}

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
            {b.id === "compte" && valeurs.length > 0
              ? <RolesCompteService texte={e.sections.find((x) => x.cle === "roles_compte_service")?.texte ?? ""} />
              : b.id === "roles" && valeurs.length > 0
              ? <RolesListe texte={e.sections.find((x) => x.cle === "roles")?.texte ?? ""} />
              : valeurs.length === 0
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
