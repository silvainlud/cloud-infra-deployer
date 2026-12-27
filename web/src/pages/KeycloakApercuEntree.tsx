// Entrée keycloak.yaml générée pour un lien + rapport de reprise : ce qui est déduit, repris tel quel, ou non repris (jamais en silence).
// Aucun repli : légende en pastilles et lignes visibles ; aucune valeur secrète n'existe dans ces données (retirées côté serveur).
import { CircleSlash, Copy, FileCode, Sparkles, Equal } from "lucide-react";
import { useState } from "react";
import type { LienPrepare, LigneRapport } from "../keycloakApi";
import { RolesListe, RolesCompteService } from "./KeycloakFiche";

const ORIGINES = {
  deduit: { titre: "Déduit", aide: "calculé à partir de Keycloak (profil, racine, formes abrégées)", Icone: Sparkles, teinte: "info", couleur: "var(--color-info)" },
  repris: { titre: "Repris tel quel", aide: "valeur de Keycloak recopiée dans le fichier", Icone: Equal, teinte: "primary", couleur: "var(--color-success)" },
  non_repris: { titre: "Non repris", aide: "ne peut pas ou ne doit pas être écrit dans le fichier", Icone: CircleSlash, teinte: "neutre", couleur: "color-mix(in oklab, var(--color-warning) 85%, var(--color-base-content))" },
} as const;

export default function KeycloakApercuEntree({ lien }: { lien: LienPrepare }) {
  const [copie, setCopie] = useState(false);
  const groupes = (["deduit", "repris", "non_repris"] as const).map((o) => ({ o, lignes: lien.rapport.filter((l: LigneRapport) => l.origine === o) })).filter((g) => g.lignes.length > 0);
  // bloc `roles:` de l'entrée générée (jusqu'à la clé suivante de même niveau) : rôles avec description et rôles agrégés, sans lire le YAML à l'œil
  const brut = lien.entree.split("\n"); const debut = brut.findIndex((x) => /^ {4}roles:/.test(x));
  const rolesTexte = debut < 0 ? "" : brut.slice(debut, debut + 1 + brut.slice(debut + 1).findIndex((x) => /^ {4}\S/.test(x) || /^\S/.test(x)) + (brut.slice(debut + 1).some((x) => /^ {4}\S/.test(x)) ? 0 : brut.length)).join("\n");
  const dc = brut.findIndex((x) => /^ {4}roles_compte_service:/.test(x));
  const compteTexte = dc < 0 ? "" : brut.slice(dc, dc + 1 + Math.max(0, brut.slice(dc + 1).findIndex((x) => /^ {4}\S/.test(x) || /^\S/.test(x)) < 0 ? brut.length : brut.slice(dc + 1).findIndex((x) => /^ {4}\S/.test(x) || /^\S/.test(x)))).join("\n");
  return (
    <div className="space-y-3" data-testid="apercu-entree">
      <div className="flex flex-wrap items-center gap-2 text-sm"><FileCode size={15} className="text-primary" /><span className="font-mono break-all">{lien.fichier}</span>
        <button className="btn btn-xs btn-ghost ml-auto" onClick={() => void navigator.clipboard?.writeText(lien.entree).then(() => setCopie(true))}><Copy size={12} />{copie ? "Copié" : "Copier l'entrée"}</button></div>
      <section aria-label="Entrée générée" className="rounded-box border border-base-300 overflow-hidden">
        <h3 className="px-3 py-2 text-sm font-medium bg-base-200/60 border-b border-base-300">Entrée générée <span className="font-normal text-base-content/70">({lien.entree.trim().split("\n").length} lignes, aucun secret)</span></h3>
        <pre className="p-3 text-xs overflow-x-auto max-h-96" data-testid="entree-yaml">{lien.entree}</pre>
      </section>
      {rolesTexte && (
        <section aria-label="Rôles repris" className="keycloak-fiche-bloc" data-testid="apercu-roles"><h4>Rôles repris</h4><RolesListe texte={rolesTexte} /></section>
      )}
      {compteTexte && (
        <section aria-label="Rôles du compte de service" className="keycloak-fiche-bloc" data-testid="apercu-compte-service"><h4>Rôles du compte de service</h4><RolesCompteService texte={compteTexte} /></section>
      )}
      <section aria-label="Rapport de reprise" className="space-y-3" data-testid="rapport">
        <ul className="flex flex-wrap gap-2" aria-label="Légende">
          {groupes.map(({ o, lignes }) => { const m = ORIGINES[o]; return <li key={o} className={`keycloak-legende keycloak-pastille`} data-ton={m.teinte}><m.Icone size={13} />{m.titre} · {lignes.length}</li>; })}
        </ul>
        {groupes.map(({ o, lignes }) => {
          const m = ORIGINES[o];
          return (
            <div key={o} data-testid={`rapport-${o}`} className="space-y-1.5">
              <p className="text-xs text-base-content/70">{m.titre} : {m.aide}</p>
              <ul className="space-y-1">
                {lignes.map((l, i) => <li key={i} className="keycloak-puce flex flex-wrap gap-x-2" style={{ ["--keycloak-puce" as string]: m.couleur }}><span className="font-mono text-base-content/70">{l.section}</span><span className="break-all">{l.detail}</span></li>)}
              </ul>
            </div>
          );
        })}
      </section>
    </div>
  );
}
