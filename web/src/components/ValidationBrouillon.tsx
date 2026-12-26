// Validation d'un brouillon : barre « Valider le brouillon (N) » puis assistant en cinq étapes jusqu'à la pull request :
// 1 Récapitulatif (retrait possible) › 2 Diffs › 3 Vérifications › 4 Création › 5 Résultat (Ouvrir la PR).
// Deux présentations du MÊME assistant : en page pleine (`ValidationWizard`, étape dans l'URL, utilisée par Liens Coolify et Confirmations) et, pour les
// pages qui ne sont pas encore passées en page (Keycloak), en modale (`ValidationBrouillon`).
// Composant d'affichage seulement : chaque page (Liens Coolify, Confirmations) lui donne SON brouillon, ses éléments et SA création de PR.
import { AlertTriangle, ArrowLeft, ArrowRight, Check, CircleCheck, CircleX, ExternalLink, FileDiff, GitPullRequest, ListChecks, Loader2, ShieldCheck, Undo2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { ApiError } from "../api";
import type { ConformiteTracking, ProposedPr } from "../types";
import DiffView from "./DiffView";

export interface ElementBrouillon { id: string; titre: string; detail?: string }
type Etape = 0 | 1 | 2 | 3 | 4;
const ETAPES = [
  { label: "Récapitulatif", icon: ListChecks }, { label: "Diffs", icon: FileDiff }, { label: "Vérifications", icon: ShieldCheck },
  { label: "Création", icon: GitPullRequest }, { label: "Résultat", icon: Check },
] as const;

interface Verif { id: string; niveau: "ok" | "warn" | "error"; texte: string }
function verifier(d: ConformiteTracking, canEdit: boolean): Verif[] {
  const v: Verif[] = [];
  v.push({ id: "role", niveau: canEdit ? "ok" : "error", texte: canEdit ? "Rôle opérateur : vous pouvez proposer la pull request." : "Le rôle opérateur (admin) est requis pour proposer la pull request." });
  v.push({ id: "vide", niveau: d.total > 0 ? "ok" : "error", texte: d.total > 0 ? `${d.total} changement${d.total > 1 ? "s" : ""} au brouillon.` : "Le brouillon est vide." });
  const obsoletes = d.sources.filter((s) => s.erreur);
  v.push(obsoletes.length ? { id: "applicable", niveau: "error", texte: obsoletes.map((s) => s.erreur).join(" ; ") } : { id: "applicable", niveau: "ok", texte: "Le brouillon s'applique au dépôt tel qu'il est maintenant." });
  v.push({ id: "publication", niveau: d.publication.disponible ? "ok" : "error", texte: d.publication.disponible ? `Publication possible vers ${d.publication.depot} (base ${d.publication.base}).` : (d.publication.raison ?? d.blocage ?? "Publication indisponible.") });
  const connu = v.some((x) => x.niveau === "error");
  if (d.blocage && !connu) v.push({ id: "blocage", niveau: "error", texte: d.blocage });
  v.push({ id: "fichiers", niveau: d.apercu.length > 3 ? "warn" : "ok", texte: `${d.apercu.length} fichier${d.apercu.length > 1 ? "s" : ""} modifié${d.apercu.length > 1 ? "s" : ""}${d.apercu.length > 3 ? " : relisez-les avec soin" : ""}.` });
  return v;
}

const CLES = ["recap", "diffs", "verifs", "creation", "resultat"] as const;
/** Étape lue dans `?etape=` (récapitulatif par défaut). */
export const etapeDepuisUrl = (v: string | null): Etape => { const i = CLES.indexOf(v as (typeof CLES)[number]); return (i < 0 ? 0 : i) as Etape; };
export const urlDeLEtape = (e: Etape): string => CLES[e];

interface Props {
  /** Nom du brouillon dans les titres (« Liens Coolify », « Confirmations »). */
  titre: string;
  suivi: ConformiteTracking;
  canEdit: boolean;
  elements: ElementBrouillon[];
  /** Retire un élément du brouillon. */
  retirer: (id: string) => Promise<unknown>;
  /** Crée la pull request de CE brouillon. */
  creer: () => Promise<ProposedPr>;
  apresCreation: () => Promise<unknown>;
}

/** Barre fixe « Valider le brouillon (N) » qui mène à la page de validation de CE brouillon (aucune modale). */
export function BarreBrouillon({ titre, nombre, vers }: { titre: string; nombre: number; vers: string }) {
  if (nombre <= 0) return null;
  return (
    <div className="sticky bottom-3 z-20 flex justify-center pointer-events-none" data-testid="barre-brouillon">
      <div className="pointer-events-auto flex items-center gap-3 rounded-box border border-primary/40 bg-base-100 shadow-lg px-4 py-2">
        <span className="text-sm"><strong>{nombre}</strong> au brouillon · {titre}</span>
        <Link className="btn btn-primary btn-sm" to={vers} data-testid="ouvrir-wizard"><ShieldCheck size={15} /> Valider le brouillon ({nombre})</Link>
      </div>
    </div>
  );
}

/** Assistant de validation : étape pilotée par le parent (URL ou état), en page pleine ou dans une modale. */
export function ValidationWizard({ titre, suivi: d, canEdit, elements, retirer, creer, apresCreation, etape, onEtape, onFermer, modal }: Props & {
  etape: Etape; onEtape: (e: Etape, remplacer?: boolean) => void; onFermer: () => void; modal?: boolean;
}) {
  const [pr, setPr] = useState<ProposedPr>();
  const [creation, setCreation] = useState(false);
  const [err, setErr] = useState<string>();
  const [busy, setBusy] = useState<string>();
  const verifs = verifier(d, canEdit);
  const bloque = verifs.some((x) => x.niveau === "error");
  const nb = d.total;
  const accessibleEtape = (i: number) => i <= 2 || (i === 3 && !bloque && nb > 0) || (i === 4 && !!pr);
  // Une adresse d'étape non permise (rechargement, lien copié) retombe sur la dernière étape permise.
  useEffect(() => {
    if (!accessibleEtape(etape)) onEtape((etape === 4 ? (nb > 0 ? 3 : 0) : bloque ? 2 : 0) as Etape, true);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [etape, bloque, nb, pr]);
  const lancer = async () => {
    setCreation(true); setErr(undefined);
    try { const r = await creer(); setPr(r); onEtape(4); await apresCreation(); } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setCreation(false); }
  };
  const retire = async (id: string) => { setBusy(id); try { await retirer(id); } catch (e) { setErr(e instanceof Error ? e.message : String(e)); } finally { setBusy(undefined); } };
  const peutSuivant = etape < 3 && !((etape === 0 && nb === 0) || (etape === 2 && bloque));
  const peutPrecedent = etape > 0 && etape < 4 && !creation;
  const suivant = () => onEtape(Math.min(etape + 1, 3) as Etape);
  // Clavier (page) : ← précédent, → ou Entrée suivant, Échap retour à la page d'origine. En modale, Échap ferme déjà nativement.
  const etat = useRef({ peutSuivant, peutPrecedent, etape });
  etat.current = { peutSuivant, peutPrecedent, etape };
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (t && (/^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName) || t.isContentEditable) || e.altKey || e.ctrlKey || e.metaKey) return;
      const x = etat.current;
      if (e.key === "Escape" && !modal) { e.preventDefault(); onFermer(); }
      else if (e.key === "ArrowLeft" && x.peutPrecedent) { e.preventDefault(); onEtape((x.etape - 1) as Etape); }
      else if ((e.key === "ArrowRight" || (e.key === "Enter" && t && !/^(BUTTON|A|SUMMARY)$/.test(t.tagName))) && x.peutSuivant) { e.preventDefault(); onEtape(Math.min(x.etape + 1, 3) as Etape); }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [modal]);

  return (
    <div className={modal ? "modal-box max-w-4xl p-0 flex flex-col max-h-[90vh]" : "card bg-base-100 border border-base-300 flex flex-col ui-carte ui-info ui-statique"} data-testid={modal ? undefined : "wizard"} aria-label={`Validation du brouillon : ${titre}`}>
      <header className="flex items-center justify-between gap-2 px-4 pt-3">
        <h2 className="font-semibold text-sm">Valider le brouillon · {titre}</h2>
        <button className="btn btn-ghost btn-xs gap-1" aria-label={modal ? "Fermer" : "Retour"} data-testid="wizard-fermer" onClick={onFermer}>{modal ? <X size={14} /> : <><ArrowLeft size={13} /> Retour à {titre}</>}</button>
      </header>
      <ol className="flex flex-wrap items-center gap-1 px-4 py-2 text-xs" aria-label="Étapes" data-testid="wizard-etapes">
        {ETAPES.map((e, i) => {
          const actif = etape === i, fait = i < etape || (i === 4 && !!pr), accessible = accessibleEtape(i);
          return (
            <li key={e.label} className="flex items-center gap-1">
              {i > 0 && <span className="w-4 h-px bg-base-300" aria-hidden="true" />}
              <button className={`btn btn-xs gap-1 ${actif ? "btn-primary" : "btn-ghost"} ${fait && !actif ? "text-success" : ""}`} disabled={!accessible || (etape === 4 && !!pr && i < 4)} aria-current={actif ? "step" : undefined} data-etape={i + 1} data-faite={fait ? "oui" : "non"} onClick={() => onEtape(i as Etape)}>
                {fait && !actif ? <Check size={12} /> : <e.icon size={12} />}{i + 1}. {e.label}
              </button>
            </li>
          );
        })}
      </ol>
      <div className="px-4 pb-2 overflow-y-auto flex-1 min-h-0 space-y-2" data-testid="wizard-contenu">
        {err && <div role="alert" className="alert alert-error text-sm" data-testid="wizard-erreur">{err}</div>}

        {etape === 0 && (
          <section aria-label="Récapitulatif" data-testid="etape-recap" className="space-y-2">
            <p className="text-sm text-base-content/70">{nb} changement{nb > 1 ? "s" : ""} seront proposés dans une pull request. Retirez ce que vous ne voulez pas y voir.</p>
            {elements.length === 0 ? <div className="alert text-sm">Le brouillon est vide.</div> : (
              <ul className="divide-y divide-base-300 rounded-box border border-base-300">
                {elements.map((e) => (
                  <li key={e.id} className="flex items-center gap-2 px-3 py-2" data-testid="recap-element" data-id={e.id}>
                    <div className="min-w-0 grow"><div className="text-sm font-medium truncate">{e.titre}</div>{e.detail && <div className="text-xs text-base-content/60 truncate">{e.detail}</div>}</div>
                    <button className="btn btn-ghost btn-xs" disabled={!canEdit || busy === e.id} onClick={() => retire(e.id)} data-testid="recap-retirer"><Undo2 size={13} /> Retirer</button>
                  </li>
                ))}
              </ul>
            )}
          </section>
        )}

        {etape === 1 && (
          <section aria-label="Différences" data-testid="etape-diffs" className="space-y-2">
            {d.apercu.length === 0 && <div className="alert text-sm">Aucun fichier modifié.</div>}
            {d.apercu.map((f, i) => (
              <details key={f.fichier} open={i === 0} className="collapse collapse-arrow bg-base-100 border border-base-300" data-testid="diff-fichier">
                <summary className="collapse-title text-sm py-2 min-h-0"><code>{f.fichier}</code></summary>
                <div className="collapse-content"><DiffView diff={f.diff} testId="diff-global" /></div>
              </details>
            ))}
          </section>
        )}

        {etape === 2 && (
          <section aria-label="Vérifications" data-testid="etape-verifs" className="space-y-1">
            <ul className="space-y-1">
              {verifs.map((x) => (
                <li key={x.id} className="flex items-start gap-2 text-sm" data-testid="verif" data-niveau={x.niveau}>
                  {x.niveau === "ok" ? <CircleCheck size={16} className="text-success shrink-0 mt-0.5" /> : x.niveau === "warn" ? <AlertTriangle size={16} className="text-warning shrink-0 mt-0.5" /> : <CircleX size={16} className="text-error shrink-0 mt-0.5" />}
                  <span>{x.texte}</span>
                </li>
              ))}
            </ul>
            {bloque && <div role="alert" className="alert alert-warning alert-soft text-sm" data-testid="verifs-bloquantes">Une erreur bloque la création : corrigez-la avant de continuer.</div>}
          </section>
        )}

        {etape === 3 && (
          <section aria-label="Création de la pull request" data-testid="etape-creation" className="space-y-2">
            <div className="rounded-box border border-base-300 p-3 text-sm space-y-1">
              <div><span className="text-base-content/60">Titre : </span><strong data-testid="pr-titre">{titre} : {nb} changement{nb > 1 ? "s" : ""}</strong></div>
              <div><span className="text-base-content/60">Dépôt : </span>{d.publication.depot} · base {d.publication.base}</div>
              <div className="text-base-content/60">Description :</div>
              <ul className="list-disc pl-5 text-xs">{elements.map((e) => <li key={e.id}>{e.titre}</li>)}</ul>
              <div className="text-xs text-base-content/50">Le serveur écrit la branche, le commit et la description ; seul ce brouillon y figure.</div>
            </div>
            {creation && <div role="status" className="alert alert-info alert-soft text-sm" data-testid="creation-en-cours"><Loader2 size={16} className="animate-spin" /> Création de la pull request en cours (branche, commit, ouverture)…</div>}
          </section>
        )}

        {etape === 4 && pr && (
          <section aria-label="Résultat" data-testid="etape-resultat" className="space-y-2">
            <div role="status" className="alert alert-success text-sm" data-testid="pr-creee"><CircleCheck size={16} /> Pull request créée : #{pr.numero} (branche {pr.branche}).</div>
            <a className="btn btn-primary btn-sm w-fit" href={pr.url} target="_blank" rel="noreferrer" data-testid="ouvrir-pr-wizard"><ExternalLink size={14} /> Ouvrir la PR</a>
          </section>
        )}
      </div>
      <footer className="flex items-center justify-between gap-2 border-t border-base-300 px-4 py-3">
        <button className="btn btn-ghost btn-sm" disabled={etape === 0 || etape === 4 || creation} onClick={() => onEtape((etape - 1) as Etape)} data-testid="wizard-precedent"><ArrowLeft size={14} /> Précédent</button>
        {etape < 3 && <button className="btn btn-primary btn-sm" disabled={(etape === 0 && nb === 0) || (etape === 2 && bloque)} onClick={suivant} data-testid="wizard-suivant">Suivant <ArrowRight size={14} /></button>}
        {etape === 3 && (
          <button className="btn btn-primary btn-sm" disabled={creation || bloque} onClick={lancer} data-testid="proposer-pr">
            {creation ? <Loader2 size={14} className="animate-spin" /> : <GitPullRequest size={14} />} {err ? "Réessayer" : "Créer la pull request"}
          </button>
        )}
        {etape === 4 && <button className="btn btn-sm" data-testid="wizard-terminer" onClick={onFermer}>Terminer</button>}
      </footer>
    </div>
  );
}

/** Variante modale (pages pas encore passées en page, ex. Keycloak) : même assistant dans une boîte de dialogue. */
export default function ValidationBrouillon(props: Props) {
  const dlg = useRef<HTMLDialogElement>(null);
  const [ouvert, setOuvert] = useState(false);
  const [cle, setCle] = useState(0);
  const [etape, setEtape] = useState<Etape>(0);
  useEffect(() => {
    const el = dlg.current;
    if (!el) return;
    if (ouvert && !el.open) el.showModal();
    if (!ouvert && el.open) el.close();
  }, [ouvert]);
  const nb = props.suivi.total;
  return (
    <>
      {nb > 0 && (
        <div className="sticky bottom-3 z-20 flex justify-center pointer-events-none" data-testid="barre-brouillon">
          <div className="pointer-events-auto flex items-center gap-3 rounded-box border border-primary/40 bg-base-100 shadow-lg px-4 py-2">
            <span className="text-sm"><strong>{nb}</strong> au brouillon · {props.titre}</span>
            <button className="btn btn-primary btn-sm" onClick={() => { setCle((c) => c + 1); setEtape(0); setOuvert(true); }} data-testid="ouvrir-wizard"><ShieldCheck size={15} /> Valider le brouillon ({nb})</button>
          </div>
        </div>
      )}
      <dialog ref={dlg} className="modal" onClose={() => setOuvert(false)} aria-label={`Validation du brouillon : ${props.titre}`} data-testid="wizard">
        {ouvert && <ValidationWizard key={cle} {...props} etape={etape} onEtape={(e) => setEtape(e)} onFermer={() => setOuvert(false)} modal />}
        <form method="dialog" className="modal-backdrop"><button aria-label="Fermer">fermer</button></form>
      </dialog>
    </>
  );
}
