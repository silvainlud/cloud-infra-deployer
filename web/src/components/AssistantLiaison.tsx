// Assistant de liaison d'une stack à sa ressource Coolify, sur UN SEUL écran : file des stacks en haut, filtres en puces (équipe, projet,
// environnement, type) combinables dans n'importe quel ordre, grille de ressources (la ressource suggérée est présélectionnée) et, à droite,
// l'aperçu du fichier proposé avec les actions. Rien n'est écrit avant « Ajouter au brouillon » ; le fichier est calculé côté serveur.
import { ArrowLeft, ArrowRight, Check, ClipboardCheck, CircleHelp, Link2, Lock, PackageSearch, RotateCw, Search, SkipForward, Sparkles } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, ApiError } from "../api";
import { equipeLabel } from "../format";
import type { LienProposition, LienRessource, LienStack } from "../types";
import KeycloakEtapes from "../pages/KeycloakEtapes";
import DiffView, { lineDiff } from "./DiffView";
import StackIcon from "./StackIcon";

const ETAPES = [{ label: "Ressource", icone: PackageSearch }, { label: "Récapitulatif", icone: ClipboardCheck }] as const;
const MAX = 60;

/** Carte à choix unique : un bouton radio natif (clavier, lecteur d'écran) habillé en carte (même rendu que l'assistant Keycloak). */
function CarteChoix({ nom, valeur, coche, desactivee, onChoisir, children, testId, id }: { nom: string; valeur: string; coche: boolean; desactivee?: boolean; onChoisir: () => void; children: React.ReactNode; testId?: string; id?: string }) {
  return (
    <label className={`relative flex items-center gap-3 rounded-box border p-3 transition-colors focus-within:outline-2 outline-primary outline-offset-2 ${desactivee ? "opacity-50 cursor-not-allowed border-base-300 bg-base-100" : `cursor-pointer ${coche ? "border-primary bg-primary/10" : "border-base-300 bg-base-100 hover:bg-base-200/60"}`}`} data-testid={testId} data-id={id}>
      <input type="radio" name={nom} value={valeur} checked={coche} disabled={desactivee} onChange={onChoisir} className="sr-only" />
      <div className="flex items-center gap-3 min-w-0 flex-1">{children}</div>
      <span className={`grid place-items-center size-5 rounded-full border shrink-0 ${coche ? "bg-primary border-primary text-primary-content" : "border-base-300"}`} aria-hidden>{coche && <Check size={12} />}</span>
    </label>
  );
}
const SANS = "(sans projet)";
const msg = (e: unknown) => (e instanceof ApiError ? e.message : String(e));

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

interface Option { id: string; label: string; n: number }
function Puces({ titre, options, valeur, onChange }: { titre: string; options: Option[]; valeur: string; onChange: (v: string) => void }) {
  if (options.length < 2) return null;
  return (
    <div className="flex flex-wrap items-center gap-2" role="group" aria-label={titre}>
      <span className="text-xs font-medium text-base-content/60 w-28 shrink-0">{titre}</span>
      <div className="flex flex-wrap gap-1.5">
        {[{ id: "", label: "Tous", n: options.reduce((a, o) => a + o.n, 0) }, ...options].map((o) => (
          <button key={o.id} type="button" className={`btn btn-xs ${valeur === o.id ? "btn-primary" : "btn-soft"}`} aria-pressed={valeur === o.id} onClick={() => onChange(o.id)}>{o.label} <span className="opacity-60">{o.n}</span></button>
        ))}
      </div>
    </div>
  );
}
const compter = (l: string[]): Option[] => { const m = new Map<string, number>(); l.forEach((x) => m.set(x, (m.get(x) ?? 0) + 1)); return [...m.entries()].sort((a, b) => a[0].localeCompare(b[0])).map(([id, n]) => ({ id, label: id, n })); };

/** Schéma de la liaison : la stack, un lien, la ressource Coolify (un point d'interrogation tant qu'elle n'est pas choisie). Commun aux deux étapes. */
function SchemaLiaison({ stack, res }: { stack: LienStack; res?: LienRessource }) {
  return (
    <div className="flex flex-wrap items-center justify-center gap-4 rounded-box bg-base-200/60 p-5" data-testid="schema-liaison">
      <div className="flex items-center gap-3"><div className="grid place-items-center size-12 rounded-xl bg-base-100 ring-1 ring-base-300" aria-hidden><StackIcon stack={stack.stack} server={stack.serveur} size={26} /></div><div><div className="font-semibold">{stack.stack.split("/").slice(-1)[0]}</div><div className="font-mono text-xs text-base-content/60">{stack.stack}</div></div></div>
      <Link2 className={res ? "text-primary" : "text-base-content/40"} size={22} aria-label={res ? "sera liée à" : "à lier à"} />
      {res
        ? <div className="flex items-center gap-3" data-testid="ressource-choisie"><div className="grid place-items-center size-12 rounded-xl bg-base-100 ring-1 ring-base-300" aria-hidden><StackIcon stack={res.nom} server={res.serveur ?? undefined} size={26} /></div><div><div className="font-semibold">{res.nom}</div><div className="text-xs text-base-content/60">{res.type} · {equipeLabel(res.equipe)} › {res.projet ?? SANS} › {res.environnement ?? SANS}</div></div></div>
        : <div className="flex items-center gap-3" data-testid="ressource-inconnue"><div className="grid place-items-center size-12 rounded-xl border-2 border-dashed border-base-content/30 text-base-content/50" aria-hidden><CircleHelp size={26} /></div><div><div className="font-semibold text-base-content/60">Ressource Coolify ?</div><div className="text-xs text-base-content/50">choisissez-la ci-dessous</div></div></div>}
    </div>
  );
}

type Faite = "ajoutee" | "passee";
interface Charge { list?: LienRessource[]; error?: string }

export default function AssistantLiaison({ file, equipes, onAdd, onClose }: {
  file: LienStack[]; equipes: string[]; onAdd: (stack: string, r: { equipe: string; uuid: string }) => Promise<void>; onClose: (ajoutees?: number) => void;
}) {
  const nbAjoutees = useRef(0);
  const [i, setI] = useState(0);
  const [etape, setEtape] = useState(0);
  const [faites, setFaites] = useState<Record<string, Faite>>({});
  const [charge, setCharge] = useState<Record<string, Charge>>({});
  const [fProjet, setFProjet] = useState("");
  const [q, setQ] = useState("");
  const [sel, setSel] = useState<LienRessource>();
  const [apercu, setApercu] = useState<{ p?: LienProposition; error?: string }>();
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  const jeton = useRef(0);
  const stack = file[i];

  // Échap : retour à la page d'origine.
  useEffect(() => {
    const k = (e: KeyboardEvent) => { if (e.key === "Escape" && !e.defaultPrevented) { e.preventDefault(); onClose(nbAjoutees.current || undefined); } };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);

  const charger = useCallback(async (t: string) => {
    setCharge((c) => ({ ...c, [t]: {} }));
    try {
      const r = await api.conformiteRessources(t);
      const m = r.equipes_illisibles[t];
      setCharge((c) => ({ ...c, [t]: { list: r.ressources, error: r.ressources.length === 0 && m ? `Équipe « ${equipeLabel(t)} » illisible : ${m}` : undefined } }));
    } catch (e) { setCharge((c) => ({ ...c, [t]: { error: msg(e) } })); }
  }, []);
  // Toutes les équipes sont lues d'emblée : les filtres se combinent sans attendre à chaque étape.
  useEffect(() => { equipes.forEach((t) => void charger(t)); }, [equipes, charger]);

  const toutes = useMemo(() => equipes.flatMap((t) => charge[t]?.list ?? []), [equipes, charge]);
  const enLecture = equipes.some((t) => !charge[t] || (!charge[t].list && !charge[t].error));
  const erreurs = equipes.filter((t) => charge[t]?.error);

  const parEquipe = toutes;
  const parProjet = parEquipe.filter((r) => !fProjet || (r.projet ?? SANS) === fProjet);
  const parEnv = parProjet;
  const needle = q.trim().toLowerCase();
  const filtrees = parEnv.filter((r) => (!needle || `${r.nom} ${equipeLabel(r.equipe)} ${r.projet ?? ""} ${r.environnement ?? ""} ${r.serveur ?? ""} ${r.type}`.toLowerCase().includes(needle)));

  const prise = (r: LienRessource) => !!r.liee_a && r.liee_a !== stack.stack;
  const suggere = useMemo(() => {
    const c = stack.candidats.map((x) => toutes.find((r) => r.uuid === x.uuid && !prise(r))).find(Boolean)?.uuid;
    if (c) return c;
    const best = toutes.filter((r) => !prise(r)).map((r) => [score(stack.stack, r.nom), r.uuid] as const).sort((a, b) => b[0] - a[0])[0];
    return best && best[0] >= 60 ? best[1] : undefined;
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [toutes, stack]);
  const triees = useMemo(() => [...filtrees].sort((a, b) =>
    Number(b.uuid === suggere) - Number(a.uuid === suggere) || Number(prise(a)) - Number(prise(b)) || score(stack.stack, b.nom) - score(stack.stack, a.nom) || a.nom.localeCompare(b.nom)),
  // eslint-disable-next-line react-hooks/exhaustive-deps
  [filtrees, suggere, stack]);
  const affichees = triees.slice(0, MAX);

  const choisir = useCallback(async (r: LienRessource) => {
    const tk = ++jeton.current;
    setSel(r); setErr(undefined); setApercu({});
    try { const p = await api.conformiteApercu(stack.stack, r.equipe, r.uuid); if (tk === jeton.current) setApercu({ p }); } catch (e) { if (tk === jeton.current) setApercu({ error: msg(e) }); }
  }, [stack.stack]);

  // Changement de stack (ou fin du chargement) : la ressource suggérée est présélectionnée, l'aperçu part tout de suite.
  const dejaSuggere = useRef<string | undefined>(undefined);
  useEffect(() => {
    const cle = `${stack.stack}|${suggere ?? ""}`;
    if (!suggere || dejaSuggere.current === cle) return;
    dejaSuggere.current = cle;
    const r = toutes.find((x) => x.uuid === suggere);
    if (r) void choisir(r);
  }, [stack.stack, suggere, toutes, choisir]);

  const suivante = (apres: Record<string, Faite>) => {
    const apresCourant = file.findIndex((s, n) => n > i && !apres[s.stack]);
    const k = apresCourant >= 0 ? apresCourant : file.findIndex((s) => !apres[s.stack]);
    if (k < 0) return onClose(nbAjoutees.current || undefined);
    jeton.current++; setI(k); setEtape(0); setSel(undefined); setApercu(undefined); setQ(""); setErr(undefined); dejaSuggere.current = undefined;
  };
  const passer = () => { const f = { ...faites, [stack.stack]: "passee" as Faite }; setFaites(f); suivante(f); };
  const ajouter = async (enchainer: boolean) => {
    if (!sel || !apercu?.p || busy) return;
    setBusy(true); setErr(undefined);
    try {
      await onAdd(stack.stack, { equipe: sel.equipe, uuid: sel.uuid }); nbAjoutees.current += 1;
      const f = { ...faites, [stack.stack]: "ajoutee" as Faite }; setFaites(f);
      if (enchainer) suivante(f); else onClose(nbAjoutees.current || undefined);
    } catch (e) { setErr(msg(e)); } finally { setBusy(false); }
  };
  const reste = file.filter((s) => !faites[s.stack] && s.stack !== stack.stack).length;

  return (
    <section className="space-y-8" aria-label="Assistant de liaison" data-testid="assistant-liaison"
      onKeyDown={(e) => { if (e.key === "Enter" && e.ctrlKey && etape === 1 && apercu?.p && !busy) { e.preventDefault(); ajouter(false); } }}>
      {file.length > 1 && (
        <p className="text-sm text-base-content/70" data-testid="assistant-progression">
          Stack <strong>{i + 1}</strong> sur {file.length}
          {Object.values(faites).filter((f) => f === "ajoutee").length > 0 && <> · {Object.values(faites).filter((f) => f === "ajoutee").length} ajoutée(s)</>}
          {Object.values(faites).filter((f) => f === "passee").length > 0 && <> · {Object.values(faites).filter((f) => f === "passee").length} passée(s)</>}
        </p>
      )}

      <nav aria-label="Progression" className="space-y-3">
        <KeycloakEtapes etapes={ETAPES} courante={etape} libelle="Étapes de la liaison" />
        <progress className="progress progress-primary w-full h-1" value={etape + 1} max={ETAPES.length} aria-label={`Étape ${etape + 1} sur ${ETAPES.length}`} />
      </nav>

      <div className="rounded-box border border-base-300 bg-base-100 p-4 sm:p-6 space-y-5 min-h-72">
        {etape === 0 ? (
          <div className="space-y-4" data-testid="etape-ressource">
            <div>
              <h2 className="font-medium">Quelle ressource Coolify ?</h2>
              <p className="text-sm text-base-content/60">La ressource suggérée est déjà choisie ; recherchez ou filtrez par projet si besoin.</p>
            </div>
            <SchemaLiaison stack={stack} res={sel} />

            {erreurs.map((t) => (
              <div key={t} role="alert" className="alert alert-error alert-soft text-sm flex-wrap" data-testid="assistant-erreur">
                <span className="flex-1">Équipe « {equipeLabel(t)} » : {charge[t]?.error}</span>
                <button className="btn btn-sm" onClick={() => charger(t)} data-testid="reessayer"><RotateCw size={14} /> Réessayer</button>
              </div>
            ))}

            <label className="input input-bordered flex items-center gap-2 w-full sm:max-w-md"><Search size={15} className="text-base-content/50" />
              <input type="search" className="grow" aria-label="Rechercher une ressource" placeholder="Rechercher (nom, projet, environnement, type…)" value={q} onChange={(e) => setQ(e.target.value)} data-testid="assistant-filtre" autoFocus />
            </label>
            <div className="space-y-2.5" role="toolbar" aria-label="Filtres">
              <Puces titre="Projet" valeur={fProjet} onChange={setFProjet} options={compter(toutes.map((r) => r.projet ?? SANS))} />
            </div>

            {enLecture && toutes.length === 0 ? (
              <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3" aria-busy="true" data-testid="assistant-squelette">{[0, 1, 2].map((k) => <div key={k} className="skeleton h-16 w-full" />)}</div>
            ) : affichees.length === 0 ? (
              <p className="text-sm text-base-content/60">Aucune ressource ne correspond aux filtres.</p>
            ) : (
              <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3" role="radiogroup" aria-label="Ressource Coolify" data-testid="assistant-liste">
                {affichees.map((r) => {
                  const bloquee = prise(r);
                  return (
                    <CarteChoix key={`${r.equipe}-${r.uuid}`} nom="ressource" valeur={r.uuid} coche={sel?.uuid === r.uuid} desactivee={bloquee} onChoisir={() => void choisir(r)} testId="assistant-option" id={r.uuid}>
                      <div className="grid place-items-center size-10 shrink-0 rounded-xl bg-base-200 ring-1 ring-base-300" aria-hidden><StackIcon stack={r.nom} server={r.serveur ?? undefined} size={22} /></div>
                      <div className="min-w-0 flex-1">
                        <div className="font-medium truncate flex items-center gap-1.5" title={r.nom}>{r.nom}
                          {r.uuid === suggere && <span className="ui-pastille" data-ton="primary"><Sparkles size={11} />suggérée</span>}
                          {r.liee_a === stack.stack && <span className="ui-pastille" data-ton="ok">déjà liée ici</span>}
                          {bloquee && <span className="ui-pastille" data-ton="neutre" title={`Déjà liée à ${r.liee_a}`}><Lock size={11} />liée</span>}
                        </div>
                        <div className="text-xs text-base-content/60 truncate">{r.type} · {r.projet ?? SANS} › {r.environnement ?? SANS}{bloquee ? ` · ${r.liee_a}` : ""}</div>
                      </div>
                    </CarteChoix>
                  );
                })}
              </div>
            )}
            {triees.length > MAX && <p className="text-xs text-base-content/60">{triees.length - MAX} autres : affinez les filtres.</p>}
          </div>
        ) : sel && (
          <div className="space-y-4" data-testid="assistant-apercu">
            <h2 className="font-medium">Récapitulatif</h2>
            <SchemaLiaison stack={stack} res={sel} />
            <div className="grid gap-3 sm:grid-cols-2 text-sm">
              <div className="rounded-box border border-success/30 bg-success/5 p-3 space-y-1"><p className="font-medium text-success flex items-center gap-1.5"><Check size={14} />Sera fait</p><p>La liaison est ajoutée au brouillon (fichier <code>.coolify.yaml</code> de la stack), à proposer avec les autres en une pull request sur cloud-infra.</p></div>
              <div className="rounded-box border border-base-300 p-3 space-y-1"><p className="font-medium flex items-center gap-1.5"><Lock size={14} />Ne sera pas fait</p><p>Aucune écriture dans Coolify ni dans le dépôt tant que la pull request n'est pas fusionnée.</p></div>
            </div>
            {!apercu?.p && !apercu?.error && <div className="space-y-2" aria-busy="true"><div className="skeleton h-4 w-2/3" /><div className="skeleton h-24 w-full" /></div>}
            {apercu?.error && (
              <div role="alert" className="alert alert-error alert-soft text-sm flex-wrap"><span className="flex-1">{apercu.error}</span>
                <button className="btn btn-sm" onClick={() => void choisir(sel)} data-testid="reessayer"><RotateCw size={14} /> Réessayer</button></div>
            )}
            {apercu?.p && (<>
              <div className="text-xs text-base-content/60"><code className="break-all">{apercu.p.fichier}</code>{apercu.p.avant === null ? " (nouveau fichier)" : ""} — {apercu.p.explication}</div>
              <DiffView diff={lineDiff(apercu.p.avant, apercu.p.apres)} testId="diff-choix" />
            </>)}
            {err && <div role="alert" className="alert alert-error text-sm" data-testid="assistant-ajout-erreur">{err}</div>}
          </div>
        )}
      </div>

      <footer className="flex flex-wrap items-center justify-between gap-2">
        <button className="btn btn-ghost" onClick={() => (etape === 0 ? onClose(nbAjoutees.current || undefined) : setEtape(0))} disabled={busy} data-testid="assistant-precedent"><ArrowLeft size={15} />{etape === 0 ? "Annuler" : "Précédent"}</button>
        <div className="flex flex-wrap items-center gap-2">
          {reste > 0 && <button className="btn btn-ghost" onClick={passer} disabled={busy} data-testid="assistant-passer"><SkipForward size={15} /> Passer cette stack</button>}
          {etape === 0
            ? <button className="btn btn-primary" onClick={() => setEtape(1)} disabled={!sel} data-testid="assistant-suivant">Suivant <ArrowRight size={15} /></button>
            : <>
                {reste > 0 && <button className="btn" disabled={!apercu?.p || busy} onClick={() => ajouter(true)} data-testid="assistant-ajouter-suivante">Ajouter et suivante <span className="badge badge-sm">{reste}</span></button>}
                <button className="btn btn-primary" disabled={!apercu?.p || busy} onClick={() => ajouter(false)} data-testid="assistant-ajouter">{busy ? <span className="loading loading-spinner loading-sm" /> : <Link2 size={15} />} Ajouter au brouillon{reste === 0 && file.length > 1 ? " et terminer" : ""}</button>
              </>}
        </div>
      </footer>
    </section>
  );
}
