// Aperçu des stacks couvertes par un périmètre (route /api/acces/apercu, réservée à `access.manage`) : une carte par stack principale
// avec ses serveurs, sous-stacks et services ; avertissement si le périmètre ne correspond à aucune stack connue (faute de frappe, stack supprimée).
import { AlertTriangle, Globe2, Server } from "lucide-react";
import { useEffect, useState } from "react";
import { accesApi, type ApercuAcces } from "../accesApi";
import StackIcon from "./StackIcon";

export default function ApercuStacks({ perimetre, compact = false, onChoisir }: { perimetre: string; compact?: boolean; onChoisir?: (p: string) => void }) {
  const [etat, setEtat] = useState<{ perimetre: string; data?: ApercuAcces; erreur?: string }>();
  const valide = /^(tous|[A-Za-z0-9][A-Za-z0-9._-]{0,62})$/.test(perimetre);
  useEffect(() => {
    if (!valide) return;
    let stop = false;
    const t = setTimeout(() => { accesApi.apercu(perimetre).then((data) => !stop && setEtat({ perimetre, data })).catch((e: Error) => !stop && setEtat({ perimetre, erreur: e.message })); }, 250);
    return () => { stop = true; clearTimeout(t); };
  }, [perimetre, valide]);
  if (!valide) return <p className="text-sm text-base-content/60" data-testid="apercu-vide">Saisissez un périmètre pour voir les stacks concernées.</p>;
  if (!etat || etat.perimetre !== perimetre) return <div className="flex items-center gap-2 text-sm text-base-content/60"><span className="loading loading-spinner loading-sm" />Recherche des stacks…</div>;
  if (etat.erreur) return <div role="alert" className="alert alert-warning text-sm">Aperçu indisponible : {etat.erreur}</div>;
  const d = etat.data!;
  if (d.stacks.length === 0) {
    return (
      <div role="alert" className="alert alert-warning text-sm items-start" data-testid="apercu-aucune">
        <AlertTriangle size={18} aria-hidden className="shrink-0 mt-0.5" />
        <div><div className="font-medium">Aucune stack ne porte ce nom</div><div className="text-xs opacity-80">Faute de frappe ou stack supprimée ? Le nom exact est le 2ᵉ segment du chemin <code>src/&lt;serveur&gt;/&lt;stack&gt;</code> dans cloud-infra. Les périmètres tiennent compte des majuscules et minuscules. Un groupe sur ce périmètre ne donnerait accès à rien.</div>
          {d.suggestions.length > 0 && onChoisir && <div className="mt-2 flex flex-wrap items-center gap-1.5 text-xs">Vouliez-vous dire {d.suggestions.map((x) => <button key={x} type="button" className="btn btn-xs btn-warning" onClick={() => onChoisir(x)}>{x}</button>)}</div>}</div>
      </div>
    );
  }
  return (
    <div className="space-y-2" data-testid="apercu-stacks">
      <div className="flex items-center gap-2 text-xs font-medium text-base-content/60">
        {d.perimetre === "tous" && <Globe2 size={14} aria-hidden />}
        {d.perimetre === "tous" ? `Toutes les stacks (${d.stacks.length})` : `${d.stacks.length} stack${d.stacks.length > 1 ? "s" : ""} concernée${d.stacks.length > 1 ? "s" : ""}`}
        {d.non_resolus > 0 && <span className="ui-pastille" data-ton="warn">{d.non_resolus} dossier{d.non_resolus > 1 ? "s" : ""} non résolu{d.non_resolus > 1 ? "s" : ""}, exclu{d.non_resolus > 1 ? "s" : ""}</span>}
      </div>
      <ul className={`grid gap-2 ${compact ? "" : "sm:grid-cols-2"}`}>
        {d.stacks.map((s) => (
          <li key={s.stack} className="flex items-start gap-3 rounded-box border border-base-300 bg-base-100 p-3">
            <div className="grid place-items-center size-10 shrink-0 rounded-xl bg-base-200/70 ring-1 ring-base-300" aria-hidden><StackIcon stack={s.stack} server={s.serveurs[0]} size={22} /></div>
            <div className="min-w-0 flex-1">
              <div className="font-semibold truncate">{s.stack}</div>
              <div className="mt-0.5 flex flex-wrap items-center gap-1.5 text-xs text-base-content/60">
                {s.serveurs.map((v) => <span key={v} className="inline-flex items-center gap-1"><Server size={11} aria-hidden />{v}</span>)}
                {s.sous_stacks.length > 0 && <span>· {s.sous_stacks.length} sous-stack{s.sous_stacks.length > 1 ? "s" : ""}</span>}
                {s.services.length > 0 && <span>· {s.services.length} service{s.services.length > 1 ? "s" : ""}</span>}
              </div>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}
