// Assistant de liaison d'une stack à sa ressource Coolify : équipe › projet › environnement › ressource › aperçu, sur un seul écran.
// Aucun <select> : des listes filtrables au clavier (flèches, Entrée), limitées à quelques dizaines de lignes. Rien n'est écrit avant
// « Ajouter au brouillon » ; le fichier proposé est calculé côté serveur (aperçu) et part ensuite par la pull request de conformité.
import { ArrowLeft, Check, ChevronRight, RotateCw, Search, SkipForward } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, ApiError } from "../api";
import { equipeLabel } from "../format";
import type { LienProposition, LienRessource, LienStack } from "../types";
import DiffView, { lineDiff } from "./DiffView";

type Etape = "equipe" | "projet" | "environnement" | "ressource" | "apercu";
const ETAPES: { id: Etape; label: string }[] = [
  { id: "equipe", label: "Équipe" }, { id: "projet", label: "Projet" }, { id: "environnement", label: "Environnement" },
  { id: "ressource", label: "Ressource" }, { id: "apercu", label: "Aperçu" },
];
const MAX = 50;
const SANS = "(sans projet)";
const msg = (e: unknown) => (e instanceof ApiError ? e.message : String(e));

interface Item { id: string; label: string; sub?: string; group?: string; badge?: string; disabled?: boolean }

/** Meilleure ressource pour une stack : nom identique, contenu, puis mots communs. */
export function score(stack: string, nom: string): number {
  const last = (stack.split("/").pop() ?? "").toLowerCase();
  const n = nom.toLowerCase();
  if (!last || !n) return 0;
  if (n === last) return 100;
  if (n.endsWith(`-${last}`) || n.startsWith(`${last}-`)) return 80;
  if (n.includes(last) || last.includes(n)) return 60;
  const w = new Set(stack.toLowerCase().split(/[\/\-_ ]+/).filter((x) => x.length > 2));
  return n.split(/[\/\-_ ]+/).filter((x) => w.has(x)).length * 20;
}

// Liste filtrable : recherche instantanée, curseur au clavier, regroupement, au plus MAX lignes affichées.
function Liste({ items, loading, error, onRetry, onPick, curseur, vide, testId, filtres }: {
  items: Item[]; loading?: boolean; error?: string; onRetry?: () => void; onPick: (id: string) => void; curseur?: string; vide: string; testId: string;
  filtres?: { id: string; label: string }[];
}) {
  const [q, setQ] = useState("");
  const [filtre, setFiltre] = useState("");
  const [cur, setCur] = useState(curseur ?? "");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { input.current?.focus(); }, [loading, error]);
  useEffect(() => { if (curseur) setCur(curseur); }, [curseur]);
  const needle = q.trim().toLowerCase();
  const all = items.filter((i) => (!filtre || i.group === filtre) && (!needle || `${i.label} ${i.sub ?? ""} ${i.group ?? ""}`.toLowerCase().includes(needle)));
  const shown = all.slice(0, MAX);
  const libres = shown.filter((i) => !i.disabled);
  const at = libres.findIndex((i) => i.id === cur);
  const move = (d: number) => { if (libres.length) setCur(libres[(Math.max(at, 0) + (at < 0 ? 0 : d) + libres.length) % libres.length].id); };
  const key = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") { e.preventDefault(); move(1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); move(-1); }
    else if (e.key === "Enter") { e.preventDefault(); e.stopPropagation(); const t = libres.find((i) => i.id === cur) ?? libres[0]; if (t) onPick(t.id); }
  };
  useEffect(() => { document.querySelector(`[data-testid="${testId}"] [data-actif=true]`)?.scrollIntoView({ block: "nearest" }); }, [cur, testId]);
  if (error) return (
    <div role="alert" className="alert alert-error alert-soft text-sm flex-wrap" data-testid="assistant-erreur">
      <span className="flex-1">{error}</span>
      {onRetry && <button className="btn btn-sm" onClick={onRetry} data-testid="reessayer"><RotateCw size={14} /> Réessayer</button>}
    </div>
  );
  if (loading) return <div className="space-y-2" data-testid="assistant-squelette" aria-busy="true">{[0, 1, 2, 3].map((i) => <div key={i} className="skeleton h-10 w-full" />)}</div>;
  let groupe: string | undefined;
  return (
    <div className="space-y-2" data-testid={testId} onKeyDown={key}>
      <label className="input input-sm input-bordered flex items-center gap-2 w-full"><Search size={14} />
        <input ref={input} type="search" aria-label="Filtrer" placeholder="Filtrer…" value={q} onChange={(e) => setQ(e.target.value)} data-testid="assistant-filtre" />
      </label>
      {filtres && filtres.length > 1 && (
        <div className="flex flex-wrap gap-1" role="toolbar" aria-label="Type">
          {[{ id: "", label: "Tous" }, ...filtres].map((f) => <button key={f.id} className={`btn btn-xs ${filtre === f.id ? "btn-primary" : "btn-ghost"}`} aria-pressed={filtre === f.id} onClick={() => setFiltre(f.id)}>{f.label}</button>)}
        </div>
      )}
      <ul className="menu menu-sm bg-base-200 rounded-box w-full max-h-72 overflow-y-auto flex-nowrap p-1" role="listbox" aria-label="Choix">
        {shown.length === 0 && <li className="px-3 py-2 text-sm text-base-content/60">{vide}</li>}
        {shown.map((i) => {
          const h = i.group && i.group !== groupe ? (groupe = i.group) : undefined;
          return (
            <li key={i.id} className="w-full" role="presentation">
              {h && <h3 className="menu-title">{h}</h3>}
              <button role="option" aria-selected={i.id === cur} disabled={i.disabled} data-actif={i.id === cur} data-testid="assistant-option" data-id={i.id}
                className={`flex items-center gap-2 ${i.id === cur ? "menu-active" : ""} ${i.disabled ? "opacity-50" : ""}`} onClick={() => onPick(i.id)} onMouseMove={() => !i.disabled && setCur(i.id)}>
                <span className="font-medium truncate">{i.label}</span>
                {i.sub && <span className="text-xs text-base-content/60 truncate">{i.sub}</span>}
                {i.badge && <span className="badge badge-primary badge-soft badge-xs ml-auto">{i.badge}</span>}
              </button>
            </li>
          );
        })}
        {all.length > MAX && <li className="px-3 py-1 text-xs text-base-content/60">{all.length - MAX} autres : affinez la recherche.</li>}
      </ul>
    </div>
  );
}

interface Sel { equipe?: string; projet?: string; env?: string; res?: LienRessource }

export default function AssistantLiaison({ file, equipes, onAdd, onClose }: {
  file: LienStack[]; equipes: string[]; onAdd: (stack: string, r: { equipe: string; uuid: string }) => Promise<void>; onClose: (ajoutees?: number) => void;
}) {
  const nbAjoutees = useRef(0);
  const box = useRef<HTMLDivElement>(null);
  const [i, setI] = useState(0);
  const [etape, setEtape] = useState<Etape>("equipe");
  const [sel, setSel] = useState<Sel>({});
  const [manuel, setManuel] = useState(false);
  const [data, setData] = useState<{ equipe: string; list?: LienRessource[]; error?: string }>();
  const [apercu, setApercu] = useState<{ p?: LienProposition; error?: string }>();
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  const stack = file[i];

  // Échap : retour à la page d'origine (sauf dans un champ de recherche non vide, où il efface d'abord).
  useEffect(() => {
    const k = (e: KeyboardEvent) => { if (e.key === "Escape" && !e.defaultPrevented) { e.preventDefault(); onClose(nbAjoutees.current || undefined); } };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);
  // L'aperçu n'a pas de champ : le focus passe à la boîte pour que Entrée ajoute au brouillon.
  useEffect(() => { if (etape === "apercu") box.current?.focus(); }, [etape]);

  const charger = useCallback(async (t: string) => {
    setData({ equipe: t });
    try {
      const r = await api.conformiteRessources(t);
      const m = r.equipes_illisibles[t];
      setData({ equipe: t, list: r.ressources, error: r.ressources.length === 0 && m ? `Équipe « ${equipeLabel(t)} » illisible : ${m}` : undefined });
    } catch (e) { setData({ equipe: t, error: msg(e) }); }
  }, []);

  const liste = data?.list ?? [];
  const projets = useMemo(() => [...new Set(liste.map((r) => r.projet ?? SANS))].sort(), [liste]);
  const envs = useMemo(() => [...new Set(liste.filter((r) => (r.projet ?? SANS) === sel.projet).map((r) => r.environnement ?? SANS))].sort(), [liste, sel.projet]);

  // Équipe unique, projet ou environnement unique : l'étape est sautée (sauf si on est revenu en arrière à la main).
  useEffect(() => {
    if (manuel) return;
    if (etape === "equipe" && equipes.length === 1) pick("equipe", equipes[0]);
    else if (etape === "projet" && data?.list && projets.length === 1) pick("projet", projets[0]);
    else if (etape === "environnement" && data?.list && envs.length === 1) pick("environnement", envs[0]);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [etape, data, manuel, equipes.length, projets.length, envs.length]);

  const apercuCharge = useCallback(async (t: string, uuid: string) => {
    setApercu({});
    try { setApercu({ p: await api.conformiteApercu(stack.stack, t, uuid) }); } catch (e) { setApercu({ error: msg(e) }); }
  }, [stack.stack]);

  function pick(e: Etape, id: string, r?: LienRessource) {
    setManuel(false); setErr(undefined);
    if (e === "equipe") { setSel({ equipe: id }); if (data?.equipe !== id) charger(id); setEtape("projet"); }
    else if (e === "projet") { setSel((s) => ({ equipe: s.equipe, projet: id })); setEtape("environnement"); }
    else if (e === "environnement") { setSel((s) => ({ ...s, env: id, res: undefined })); setEtape("ressource"); }
    else if (r) { setSel((s) => ({ ...s, res: r })); setEtape("apercu"); apercuCharge(r.equipe, r.uuid); }
  }
  const retour = (e: Etape) => { setManuel(true); setErr(undefined); setEtape(e); };

  const suivante = (reste: boolean) => {
    if (!reste) return onClose(nbAjoutees.current || undefined);
    setI((n) => n + 1); setSel({ equipe: sel.equipe }); setApercu(undefined); setManuel(false);
    setEtape(sel.equipe ? "projet" : "equipe");
  };
  const ajouter = async (enchainer: boolean) => {
    if (!sel.res || !apercu?.p || busy) return;
    setBusy(true); setErr(undefined);
    try { await onAdd(stack.stack, { equipe: sel.res.equipe, uuid: sel.res.uuid }); nbAjoutees.current += 1; suivante(enchainer && i + 1 < file.length); } catch (e) { setErr(msg(e)); } finally { setBusy(false); }
  };

  const items = (): Item[] => {
    if (etape === "equipe") return equipes.map((t) => ({ id: t, label: equipeLabel(t) }));
    if (etape === "projet") return projets.map((p) => ({ id: p, label: p, sub: `${liste.filter((r) => (r.projet ?? SANS) === p).length} ressources` }));
    if (etape === "environnement") return envs.map((e) => ({ id: e, label: e, sub: `${liste.filter((r) => (r.projet ?? SANS) === sel.projet && (r.environnement ?? SANS) === e).length} ressources` }));
    return [];
  };
  const ressources = useMemo(() => liste.filter((r) => (r.projet ?? SANS) === sel.projet && (r.environnement ?? SANS) === sel.env), [liste, sel.projet, sel.env]);
  const suggere = useMemo(() => {
    const c = stack.candidats.find((x) => ressources.some((r) => r.uuid === x.uuid))?.uuid;
    if (c) return c;
    const best = [...ressources].filter((r) => !r.liee_a || r.liee_a === stack.stack).map((r) => [score(stack.stack, r.nom), r.uuid] as const).sort((a, b) => b[0] - a[0])[0];
    return best && best[0] >= 60 ? best[1] : undefined;
  }, [ressources, stack]);
  const types = [...new Set(ressources.map((r) => r.type))].sort().map((t) => ({ id: t, label: t }));
  const valeur = (e: Etape) => (e === "equipe" && sel.equipe ? equipeLabel(sel.equipe) : e === "projet" ? sel.projet : e === "environnement" ? sel.env : e === "ressource" ? sel.res?.nom : undefined);
  const rang = ETAPES.findIndex((x) => x.id === etape);

  return (
    <section className="card bg-base-100 border border-base-300 ui-carte ui-info ui-statique" data-testid="assistant-liaison" aria-label="Assistant de liaison"
      onKeyDown={(e) => { if (etape === "apercu" && e.key === "Enter" && !busy) { e.preventDefault(); ajouter(false); } }}>
      <div ref={box} tabIndex={-1} className="card-body space-y-4 outline-none">
        <div className="flex items-start gap-2">
          <div className="flex-1 min-w-0">
            <h2 className="font-semibold">Lier <code className="font-mono">{stack.stack}</code></h2>
            {file.length > 1 && <div className="text-xs text-base-content/60" data-testid="assistant-progression">Stack {i + 1} sur {file.length}</div>}
          </div>
          <button className="btn btn-ghost btn-sm gap-1" aria-label="Retour à Liens Coolify" data-testid="assistant-retour" onClick={() => onClose(nbAjoutees.current || undefined)}><ArrowLeft size={14} /> Retour à Liens Coolify</button>
        </div>
        <ol className="flex flex-wrap items-center gap-1 text-xs" aria-label="Étapes" data-testid="assistant-fil">
          {ETAPES.map((s, k) => {
            const ok = k < rang;
            return (
              <li key={s.id} className="flex items-center gap-1">
                {k > 0 && <ChevronRight size={12} className="opacity-40" />}
                <button className={`btn btn-xs ${k === rang ? "btn-primary" : "btn-ghost"}`} disabled={!ok} aria-current={k === rang ? "step" : undefined} data-etape={s.id} onClick={() => retour(s.id)}>
                  {ok && <Check size={11} />}{s.label}{ok && valeur(s.id) ? <span className="opacity-70">· {valeur(s.id)}</span> : null}
                </button>
              </li>
            );
          })}
        </ol>
        {etape !== "ressource" && etape !== "apercu" && (
          <Liste key={`${etape}-${i}`} testId="assistant-liste" items={items()} loading={etape !== "equipe" && !data?.list && !data?.error} error={etape !== "equipe" ? data?.error : undefined}
            onRetry={() => sel.equipe && charger(sel.equipe)} onPick={(id) => pick(etape, id)} vide="Aucun choix." curseur={etape === "equipe" ? sel.equipe : etape === "projet" ? sel.projet : sel.env} />
        )}
        {etape === "ressource" && (
          <Liste key={`ressource-${i}-${sel.projet}-${sel.env}`} testId="assistant-liste" loading={false}
            items={ressources.map((r) => ({ id: r.uuid, label: r.nom, sub: r.serveur ?? undefined, group: r.type, badge: r.uuid === suggere ? "suggérée" : r.liee_a === stack.stack ? "déjà liée ici" : undefined, ...(r.liee_a && r.liee_a !== stack.stack ? { sub: `déjà liée : ${r.liee_a}`, disabled: true } : {}) }))}
            filtres={types} curseur={suggere} vide="Aucune ressource." onPick={(id) => { const r = ressources.find((x) => x.uuid === id); if (r) pick("ressource", id, r); }} />
        )}
        {etape === "apercu" && (
          <div className="space-y-2" data-testid="assistant-apercu">
            {!apercu?.p && !apercu?.error && <div className="space-y-2" aria-busy="true" data-testid="assistant-squelette"><div className="skeleton h-4 w-2/3" /><div className="skeleton h-24 w-full" /></div>}
            {apercu?.error && (
              <div role="alert" className="alert alert-error alert-soft text-sm flex-wrap"><span className="flex-1">{apercu.error}</span>
                <button className="btn btn-sm" onClick={() => sel.res && apercuCharge(sel.res.equipe, sel.res.uuid)} data-testid="reessayer"><RotateCw size={14} /> Réessayer</button></div>
            )}
            {apercu?.p && (<>
              <div className="text-xs text-base-content/60"><code>{apercu.p.fichier}</code>{apercu.p.avant === null ? " (nouveau fichier)" : ""} — {apercu.p.explication}</div>
              <DiffView diff={lineDiff(apercu.p.avant, apercu.p.apres)} testId="diff-choix" />
            </>)}
          </div>
        )}
        {err && <div role="alert" className="alert alert-error text-sm" data-testid="assistant-ajout-erreur">{err}</div>}
        <div className="mt-2 flex flex-wrap items-center justify-end gap-2">
          <span className="mr-auto text-xs text-base-content/50 hidden sm:inline">↑↓ choisir · Entrée valider · Échap retour</span>
          {file.length > i + 1 && <button className="btn btn-ghost btn-sm" onClick={() => suivante(true)} data-testid="assistant-passer"><SkipForward size={14} /> Passer</button>}
          {etape === "apercu" && (<>
            {file.length > i + 1 && <button className="btn btn-sm" disabled={!apercu?.p || busy} onClick={() => ajouter(true)} data-testid="assistant-ajouter-suivante">Ajouter et suivante</button>}
            <button className="btn btn-primary btn-sm" disabled={!apercu?.p || busy} onClick={() => ajouter(false)} data-testid="assistant-ajouter">{busy ? <span className="loading loading-spinner loading-xs" /> : <Check size={14} />} Ajouter au brouillon</button>
          </>)}
        </div>
      </div>
    </section>
  );
}
