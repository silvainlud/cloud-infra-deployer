// Entrée keycloak.yaml générée pour un lien + rapport de reprise : ce qui est déduit, repris tel quel, ou non repris (jamais en silence).
// Sections repliables (<details>) ; aucune valeur secrète n'existe dans ces données (retirées côté serveur).
import { CircleSlash, Copy, FileCode, Sparkles, Equal } from "lucide-react";
import { useState } from "react";
import type { LienPrepare, LigneRapport } from "../keycloakApi";

const ORIGINES = {
  deduit: { titre: "Déduit", aide: "calculé à partir de Keycloak (profil, racine, formes abrégées)", Icone: Sparkles, ton: "text-info" },
  repris: { titre: "Repris tel quel", aide: "valeur de Keycloak recopiée dans le fichier", Icone: Equal, ton: "text-success" },
  non_repris: { titre: "Non repris", aide: "ne peut pas ou ne doit pas être écrit dans le fichier", Icone: CircleSlash, ton: "text-ambre" },
} as const;

export default function KeycloakApercuEntree({ lien }: { lien: LienPrepare }) {
  const [copie, setCopie] = useState(false);
  const groupes = (["deduit", "repris", "non_repris"] as const).map((o) => ({ o, lignes: lien.rapport.filter((l: LigneRapport) => l.origine === o) })).filter((g) => g.lignes.length > 0);
  return (
    <div className="space-y-3" data-testid="apercu-entree">
      <div className="flex flex-wrap items-center gap-2 text-sm"><FileCode size={15} className="text-primary" /><span className="font-mono break-all">{lien.fichier}</span>
        <button className="btn btn-xs btn-ghost ml-auto" onClick={() => void navigator.clipboard?.writeText(lien.entree).then(() => setCopie(true))}><Copy size={12} />{copie ? "Copié" : "Copier l'entrée"}</button></div>
      <details open className="rounded-box border border-base-300">
        <summary className="cursor-pointer px-3 py-2 text-sm font-medium">Entrée générée ({lien.entree.trim().split("\n").length} lignes, aucun secret)</summary>
        <pre className="bg-base-200 p-3 text-xs overflow-x-auto max-h-96 rounded-b-box" data-testid="entree-yaml">{lien.entree}</pre>
      </details>
      {groupes.map(({ o, lignes }) => {
        const m = ORIGINES[o];
        return (
          <details key={o} open={o === "non_repris"} className="rounded-box border border-base-300" data-testid={`rapport-${o}`}>
            <summary className={`cursor-pointer px-3 py-2 text-sm font-medium flex items-center gap-2 ${m.ton}`}><m.Icone size={15} />{m.titre} ({lignes.length})<span className="text-xs font-normal text-base-content/60">— {m.aide}</span></summary>
            <ul className="divide-y divide-base-300 text-xs">
              {lignes.map((l, i) => <li key={i} className="px-3 py-1.5 flex flex-wrap gap-x-2"><span className="font-mono text-base-content/70">{l.section}</span><span className="break-all">{l.detail}</span></li>)}
            </ul>
          </details>
        );
      })}
    </div>
  );
}
