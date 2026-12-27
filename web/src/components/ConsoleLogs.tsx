import { ArrowDownToLine, Pause, Search, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { StatusIcon } from "../flow/stepGraph";
import type { StepView } from "../flow/liveSteps";
import { fmtTime } from "../format";
import type { TraceEvent } from "../types";

type Niveau = "tous" | "warn" | "error";
const RANG = { debug: 0, info: 1, warn: 2, error: 3 } as const;
const SEUIL: Record<Niveau, number> = { tous: 0, warn: RANG.warn, error: RANG.error };

/**
 * Console des logs d'une tâche : filtre par étape (puces ou clic sur l'étiquette d'une ligne), par niveau et par texte,
 * suivi automatique de la fin qui se met en pause dès qu'on remonte et reprend d'un clic.
 */
export function ConsoleLogs({ events, steps, active, onPick, running, hauteur = "36rem" }: {
  events: TraceEvent[]; steps: StepView[]; active: string | null; onPick: (name: string | null) => void; running: boolean; hauteur?: string;
}) {
  const [niveau, setNiveau] = useState<Niveau>("tous");
  const [texte, setTexte] = useState("");
  const [suivi, setSuivi] = useState(true);
  const corps = useRef<HTMLDivElement>(null);
  const vus = useRef(0);
  const [nouveaux, setNouveaux] = useState(0);

  const lignes = useMemo(() => {
    const t = texte.trim().toLowerCase();
    return events.filter((e) => RANG[e.level] >= SEUIL[niveau] && (!active || e.step === active) && (!t || `${e.step} ${e.message}`.toLowerCase().includes(t)));
  }, [events, niveau, texte, active]);
  const parEtape = useMemo(() => {
    const m = new Map<string, number>();
    for (const e of events) m.set(e.step, (m.get(e.step) ?? 0) + 1);
    return m;
  }, [events]);

  // Suivi automatique : tant qu'il est actif, la fin de la console reste visible ; sinon on compte ce qui arrive.
  useEffect(() => {
    const el = corps.current;
    if (!el) return;
    if (suivi) { el.scrollTop = el.scrollHeight; vus.current = lignes.length; setNouveaux(0); }
    else setNouveaux(Math.max(0, lignes.length - vus.current));
  }, [lignes.length, suivi, active]);
  const onScroll = () => {
    const el = corps.current;
    if (!el) return;
    const bas = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
    if (bas && !suivi) setSuivi(true);
    else if (!bas && suivi) { vus.current = lignes.length; setSuivi(false); }
  };
  const reprendre = () => { setSuivi(true); };

  const chip = (sel: boolean) => `btn btn-xs rounded-full gap-1 ${sel ? "btn-primary" : "btn-ghost border border-base-300"}`;
  return (
    <div className="ui-console flex flex-col overflow-hidden" data-testid="console-logs">
      <div className="flex flex-wrap items-center gap-2 border-b border-base-300 px-3 py-2">
        <label className="input input-xs input-bordered flex items-center gap-1.5 flex-1 min-w-40">
          <Search size={12} className="opacity-60" />
          <input type="search" className="grow" placeholder="Filtrer les logs…" value={texte} onChange={(e) => setTexte(e.target.value)} aria-label="Filtrer les logs" />
        </label>
        <div className="flex gap-1" role="group" aria-label="Niveau">
          {([["tous", "Tous"], ["warn", "Avertissements+"], ["error", "Erreurs"]] as const).map(([k, l]) => <button key={k} type="button" className={chip(niveau === k)} onClick={() => setNiveau(k)}>{l}</button>)}
        </div>
      </div>
      <div className="flex gap-1.5 overflow-x-auto border-b border-base-300 px-3 py-2" role="group" aria-label="Étapes" data-testid="puces-etapes">
        <button type="button" className={chip(active === null)} onClick={() => onPick(null)}>Toutes <span className="opacity-70">{events.length}</span></button>
        {steps.map((s) => (
          <button key={s.name} type="button" className={`${chip(active === s.name)} shrink-0`} onClick={() => onPick(active === s.name ? null : s.name)} title={s.name}>
            <StatusIcon s={s.status} size={12} />{s.name.split(" · ")[0]}{s.name.includes(" · ") && <span className="opacity-60">· {s.name.split(" · ").slice(1).join(" · ")}</span>}
            <span className="opacity-70">{parEtape.get(s.name) ?? 0}</span>
          </button>
        ))}
      </div>
      <div className="relative">
        <div ref={corps} onScroll={onScroll} className="ui-console-corps py-2" style={{ height: hauteur }} data-testid="logs" tabIndex={0} aria-live="off">
          {lignes.length === 0 && <div className="px-3 py-6 text-center opacity-60">Aucune ligne{active || texte || niveau !== "tous" ? " pour ce filtre" : " pour l'instant"}.</div>}
          {lignes.map((e, i) => (
            <div key={i} className="ui-console-ligne" data-niveau={e.level} data-actif={active === e.step}>
              <span className="opacity-60 shrink-0 tabular-nums">{fmtTime(e.at)}</span>
              <button type="button" className="shrink-0 max-w-40 truncate text-left text-primary hover:underline" onClick={() => onPick(active === e.step ? null : e.step)} title={`Filtrer sur « ${e.step} »`}>[{e.step}]</button>
              <span className="min-w-0">{e.message}</span>
            </div>
          ))}
          {running && <div className="px-3 opacity-60 animate-pulse">… en cours</div>}
        </div>
        {!suivi && (
          <button type="button" className="btn btn-primary btn-sm absolute bottom-3 right-4 shadow-lg gap-1.5" onClick={() => { reprendre(); if (corps.current) corps.current.scrollTop = corps.current.scrollHeight; }} data-testid="reprendre-suivi">
            <ArrowDownToLine size={14} />{nouveaux > 0 ? `${nouveaux} nouvelle${nouveaux > 1 ? "s" : ""} ligne${nouveaux > 1 ? "s" : ""}` : "Suivre la fin"}
          </button>
        )}
      </div>
      <div className="flex items-center gap-2 border-t border-base-300 px-3 py-1.5 text-xs opacity-80">
        {suivi ? <><span className="ui-direct-point" style={{ visibility: running ? "visible" : "hidden" }} />{running ? "Suivi en direct" : "Fin de la tâche"}</> : <><Pause size={12} />Suivi en pause</>}
        <span className="ml-auto tabular-nums">{lignes.length} / {events.length} ligne(s)</span>
        {active && <button type="button" className="btn btn-ghost btn-xs gap-1" onClick={() => onPick(null)}><X size={12} />{active}</button>}
      </div>
    </div>
  );
}
