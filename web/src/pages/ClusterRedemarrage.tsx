// Assistant pleine page de redémarrage d'un cluster : Choix → Vérifications préalables (aperçu, rien n'est écrit) → Récapitulatif
// (avec un second écran de confirmation forte au besoin) → Confirmation (mot retapé, ré-authentification récente).
// L'état du choix vit dans l'adresse (?mode=&membres=&optionnelles=&reprise=) : il survit à la reconnexion.
import { AlertTriangle, ArrowLeft, ArrowRight, CheckCircle2, CircleAlert, CircleHelp, Loader2, RotateCw, ShieldAlert, XCircle } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { Boxes } from "lucide-react";
import { api, ApiError } from "../api";
import { causesEchec, clustersApi, type IssueTache, type ModeCluster } from "../clustersApi";
import { useAsync } from "../hooks";
import { useFilAriane } from "../components/FilAriane";
import { PageHero, PastilleUi } from "../components/PageHero";
import type { Run, StepReport } from "../types";

type Etape = "choix" | "verif" | "recap" | "forte" | "confirmation";
const ETAPES: [Etape, string][] = [["choix", "Choix"], ["verif", "Vérifications préalables"], ["recap", "Récapitulatif"], ["confirmation", "Confirmation"]];
const MOT: Record<ModeCluster, string> = { redemarrer: "redemarrer", redeployer: "redeployer" };
const LIBELLE: Record<ModeCluster, { titre: string; texte: string }> = {
  redemarrer: { titre: "Redémarrer", texte: "Relance les conteneurs actuels, un membre à la fois." },
  redeployer: { titre: "Redéployer", texte: "Reconstruit depuis la dernière révision de cloud-infra, un membre à la fois." },
};
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function Pas({ etape }: { etape: Etape }) {
  const i = ETAPES.findIndex(([k]) => k === (etape === "forte" ? "recap" : etape));
  return (
    <ul className="steps steps-horizontal w-full text-xs" aria-label="Étapes">
      {ETAPES.map(([k, l], n) => <li key={k} className={`step ${n <= i ? "step-primary" : ""}`} aria-current={n === i ? "step" : undefined}>{l}</li>)}
    </ul>
  );
}

function EtapeIcone({ s }: { s: StepReport["status"] }) {
  if (s === "ok") return <CheckCircle2 size={16} className="text-success shrink-0" aria-hidden />;
  if (s === "failed") return <XCircle size={16} className="text-error shrink-0" aria-hidden />;
  if (s === "warning") return <AlertTriangle size={16} className="text-warning shrink-0" aria-hidden />;
  return <CircleHelp size={16} className="text-base-content/50 shrink-0" aria-hidden />;
}

export default function ClusterRedemarrage() {
  const { nom = "" } = useParams();
  const nav = useNavigate();
  const [q] = useSearchParams();
  const detail = useAsync(() => clustersApi.detail(nom), [nom]);
  const d = detail.data;
  useFilAriane("Redémarrage");

  const [etape, setEtape] = useState<Etape>("choix");
  const [mode, setMode] = useState<ModeCluster>(q.get("mode") === "redeployer" ? "redeployer" : "redemarrer");
  const [choisis, setChoisis] = useState<string[] | null>(q.get("membres") ? q.get("membres")!.split(",") : null);
  const [optionnelles, setOptionnelles] = useState(q.get("optionnelles") === "1");
  const reprise = q.get("reprise") || undefined;
  const [verif, setVerif] = useState<{ issue?: IssueTache; run?: Run; erreur?: ApiError | Error; enCours: boolean }>({ enCours: false });
  const [forte, setForte] = useState(false);
  const [forteCochee, setForteCochee] = useState(false);
  const [mot, setMot] = useState("");
  const [envoi, setEnvoi] = useState(false);
  const [refus, setRefus] = useState<ApiError | Error | null>(null);
  const annule = useRef(false);
  // Remis à faux au montage : sous StrictMode (ou après un rechargement à chaud) le nettoyage s'exécute une fois tout de suite et figerait l'interrogation.
  useEffect(() => { annule.current = false; return () => { annule.current = true; }; }, []);

  const tous = useMemo(() => d?.definition ? Object.keys(d.definition.membres) : [], [d]);
  const membres = choisis ?? tous;
  const partiel = membres.length < tous.length;
  const aOptionnelles = !!d?.etat?.membres.some((m) => m.ressources.some((r) => r.optionnelle));

  const params = (extra: Record<string, unknown> = {}) => ({
    cluster: nom, mode, ...(partiel ? { membres } : {}), ...(optionnelles ? { avec_optionnelles: true } : {}), ...(reprise ? { reprise_de: reprise } : {}), ...extra,
  });
  const urlRetour = () => {
    const p = new URLSearchParams({ mode });
    if (partiel) p.set("membres", membres.join(","));
    if (optionnelles) p.set("optionnelles", "1");
    if (reprise) p.set("reprise", reprise);
    return `/clusters/${encodeURIComponent(nom)}/redemarrage?${p}`;
  };

  const verifier = async () => {
    setEtape("verif"); setVerif({ enCours: true });
    try {
      const id = await clustersApi.lancer(params({ apercu: true }));
      let issue = await clustersApi.issue(id);
      while (!issue.termine && !annule.current) { await sleep(600); issue = await clustersApi.issue(id); }
      if (!issue.termine) return; // assistant quitté pendant l'attente : rien à afficher
      const run = await api.run(id).catch(() => undefined);
      setVerif({ issue, run, enCours: false });
    } catch (e) { setVerif({ erreur: e as Error, enCours: false }); }
  };

  const apercu = verif.issue?.statut === "succeeded" ? verif.issue.resultat?.membres ?? [] : [];
  const impact = apercu.some((m) => m.impact);
  const seuilAtteint = !!d?.etat && d.etat.operations_24h >= d.etat.seuil_par_jour;
  const exigeForte = impact || seuilAtteint || forte;

  const lancer = async () => {
    setEnvoi(true); setRefus(null);
    try {
      const id = await clustersApi.lancer(params({ confirmation: mot, ...(exigeForte ? { confirmation_forte: true } : {}) }));
      nav(`/runs/${id}`);
    } catch (e) {
      const err = e as ApiError;
      if (err.code === "confirmation_forte_requise") { setForte(true); setForteCochee(false); setEtape("forte"); }
      else setRefus(err);
      setEnvoi(false);
    }
  };

  if (detail.error && !d) return <div role="alert" className="alert alert-error">{detail.error.message}</div>;
  if (!d) return <div className="grid place-items-center py-10"><span className="loading loading-spinner loading-lg" /></div>;
  const retour = `/clusters/${encodeURIComponent(nom)}`;
  const bloque = d.mode_ecriture !== "ecriture" ? "Le redémarrage est désactivé : l'aperçu reste possible en lecture seule." : !d.peut_lancer ? "Réservé aux administrateurs de ce cluster." : d.en_operation ? "Une opération est déjà en cours sur ce cluster." : null;
  const reauth = refus instanceof ApiError && refus.code === "validation_supplementaire_requise";
  const motAttendu = MOT[mode];

  return (
    <div className="space-y-6">
      <PageHero icon={Boxes} titre={`${LIBELLE[mode].titre} ${d.definition.titre}`} sousTitre={reprise ? <>Reprise de la tâche <code>{reprise}</code> : les membres déjà terminés sont sautés.</> : "Un membre à la fois ; arrêt au premier échec."} />
      <Pas etape={etape} />
      {bloque && <div role="alert" className="alert alert-warning text-sm" data-testid="cluster-bloque"><ShieldAlert size={16} /><span>{bloque}</span></div>}

      {etape === "choix" && (
        <section className="space-y-5" data-testid="etape-choix">
          <div className="grid gap-3 sm:grid-cols-2">
            {d.definition.modes.map((m) => (
              <div key={m} role="radio" aria-checked={mode === m} tabIndex={0} data-mode={m}
                className={`card bg-base-100 border border-base-300 ui-carte cursor-pointer ${mode === m ? "ui-selectionnee ui-info" : "ui-neutre"}`}
                onClick={() => setMode(m)} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setMode(m); } }}>
                <div className="card-body gap-1 p-4"><h2 className="font-semibold">{LIBELLE[m].titre}</h2><p className="text-sm text-base-content/70">{LIBELLE[m].texte}</p></div>
              </div>
            ))}
          </div>
          <div>
            <h2 className="font-semibold mb-2">Membres</h2>
            <div className="grid gap-3 sm:grid-cols-2">
              {tous.map((id) => {
                const on = membres.includes(id);
                const bascule = () => setChoisis(on ? membres.filter((x) => x !== id) : tous.filter((x) => x === id || membres.includes(x)));
                return (
                  <div key={id} role="checkbox" aria-checked={on} tabIndex={0} data-membre={id}
                    className={`card bg-base-100 border border-base-300 ui-carte cursor-pointer ${on ? "ui-selectionnee ui-ok" : "ui-neutre"}`}
                    onClick={bascule} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); bascule(); } }}>
                    <div className="card-body gap-1 p-4"><h3 className="font-semibold">{d.definition.membres[id].titre}</h3><p className="text-xs text-base-content/60">{on ? "Inclus" : "Exclu"}</p></div>
                  </div>
                );
              })}
            </div>
            {partiel && <p className="text-xs text-base-content/60 mt-2">Sélection partielle : mode réparation (les autres membres doivent être sains).</p>}
          </div>
          {aOptionnelles && (
            <label className="flex items-start gap-2 cursor-pointer text-sm">
              <input type="checkbox" className="checkbox checkbox-sm mt-0.5" checked={optionnelles} onChange={(e) => setOptionnelles(e.target.checked)} data-testid="avec-optionnelles" />
              <span>Inclure les ressources optionnelles <span className="text-base-content/60">(peut couper une fonction du cluster)</span></span>
            </label>
          )}
          <div className="flex gap-2">
            <button className="btn btn-primary cursor-pointer" disabled={membres.length === 0} onClick={verifier} data-testid="continuer-verif">Vérifier<ArrowRight size={16} /></button>
            <Link className="btn btn-ghost cursor-pointer" to={retour}>Annuler</Link>
          </div>
        </section>
      )}

      {etape === "verif" && (
        <section className="space-y-4" data-testid="etape-verif">
          {verif.enCours && <div className="flex items-center gap-2 text-sm"><Loader2 size={16} className="animate-spin" />Contrôles préalables en cours (rien n'est modifié)…</div>}
          {verif.erreur && <div role="alert" className="alert alert-error text-sm">{verif.erreur.message}</div>}
          {verif.issue && verif.issue.termine && verif.issue.statut !== "succeeded" && (
            <div role="alert" className="alert alert-error text-sm items-start" data-testid="verif-refusee">
              <CircleAlert size={16} className="mt-0.5 shrink-0" />
              <div className="min-w-0 space-y-1">
                <p className="font-medium">Les vérifications ont échoué.</p>
                <ul className="list-disc pl-4 space-y-0.5">{causesEchec(verif.issue, verif.run).map((c, i) => <li key={i} className="break-words">{c}</li>)}</ul>
                <p><Link className="link" to={`/runs/${verif.issue.id}`}>Voir la tâche et ses journaux</Link></p>
              </div>
            </div>
          )}
          {verif.run?.report && (
            <div className="grid gap-2 md:grid-cols-2">
              {verif.run.report.steps.map((s, i) => (
                <div key={i} className={`card bg-base-100 border border-base-300 ui-carte ui-statique ${s.status === "ok" ? "ui-ok" : s.status === "failed" ? "ui-erreur" : "ui-examiner"}`}>
                  <div className="card-body gap-1 p-3"><div className="flex items-center gap-2 font-medium text-sm"><EtapeIcone s={s.status} />{s.name}</div>{s.detail && <p className="text-xs text-base-content/70 break-words">{s.detail}</p>}</div>
                </div>
              ))}
            </div>
          )}
          <div className="flex gap-2">
            <button className="btn btn-ghost cursor-pointer" onClick={() => setEtape("choix")}><ArrowLeft size={16} />Modifier le choix</button>
            <button className="btn btn-primary cursor-pointer" disabled={verif.issue?.statut !== "succeeded" || !!bloque} title={bloque ?? undefined} onClick={() => setEtape("recap")} data-testid="continuer-recap">Continuer<ArrowRight size={16} /></button>
            {verif.issue && <button className="btn btn-ghost cursor-pointer" onClick={verifier}><RotateCw size={16} />Revérifier</button>}
          </div>
        </section>
      )}

      {etape === "recap" && (
        <section className="space-y-4" data-testid="etape-recap">
          <h2 className="font-semibold">Ordre des opérations</h2>
          <ol className="grid gap-3 md:grid-cols-2">
            {apercu.map((m, i) => (
              <li key={m.id} className="card bg-base-100 border border-base-300 ui-carte ui-statique ui-neutre"><div className="card-body gap-1 p-4">
                <div className="flex items-center justify-between"><span className="font-semibold">{i + 1}. {d.definition.membres[m.id]?.titre ?? m.id}</span>{m.impact && <PastilleUi ton="bad">Impact</PastilleUi>}</div>
                {m.stacks && m.stacks.length > 0 && <p className="text-xs text-base-content/60">{m.stacks.join(", ")}</p>}
              </div></li>
            ))}
          </ol>
          <p className="text-sm text-base-content/70">Chaque membre doit redevenir sain et le groupe converger avant de passer au suivant ; le premier échec arrête tout et la tâche pourra être reprise.</p>
          {seuilAtteint && <div role="alert" className="alert alert-warning text-sm"><AlertTriangle size={16} /><span>{d.etat!.operations_24h} opération(s) sur les dernières 24 h (seuil {d.etat!.seuil_par_jour}) : confirmation forte requise.</span></div>}
          <div className="flex gap-2">
            <button className="btn btn-ghost cursor-pointer" onClick={() => setEtape("verif")}><ArrowLeft size={16} />Retour</button>
            <button className="btn btn-primary cursor-pointer" onClick={() => { setForteCochee(false); setEtape(exigeForte ? "forte" : "confirmation"); }} data-testid="continuer-confirmation">Continuer<ArrowRight size={16} /></button>
          </div>
        </section>
      )}

      {etape === "forte" && (
        <section className="space-y-4" data-testid="etape-forte">
          <div role="alert" className="alert alert-error"><ShieldAlert size={18} /><div>
            <div className="font-semibold">Confirmation forte</div>
            <div className="text-sm">{impact ? "Une ressource à impact est incluse : une fonction du cluster sera coupée pendant l'opération." : "Le seuil d'opérations du jour est atteint."}</div>
          </div></div>
          <label className="flex items-start gap-2 cursor-pointer text-sm">
            <input type="checkbox" className="checkbox checkbox-error checkbox-sm mt-0.5" checked={forteCochee} onChange={(e) => setForteCochee(e.target.checked)} data-testid="case-forte" />
            <span>Je comprends l'impact et je veux poursuivre.</span>
          </label>
          <div className="flex gap-2">
            <button className="btn btn-ghost cursor-pointer" onClick={() => setEtape("recap")}><ArrowLeft size={16} />Retour</button>
            <button className="btn btn-error cursor-pointer" disabled={!forteCochee} onClick={() => setEtape("confirmation")} data-testid="forte-continuer">Continuer<ArrowRight size={16} /></button>
          </div>
        </section>
      )}

      {etape === "confirmation" && (
        <section className="space-y-4 max-w-xl" data-testid="etape-confirmation">
          <label className="block text-sm">Retapez <code className="font-semibold">{motAttendu}</code> pour confirmer
            <input className="input input-bordered w-full mt-1 font-mono" value={mot} onChange={(e) => setMot(e.target.value)} autoFocus autoComplete="off" spellCheck={false} data-testid="confirmation-mot" />
          </label>
          {refus && (
            <div role="alert" className="alert alert-error text-sm" data-testid="refus"><span>{refus.message}</span>
              {reauth && <a className="btn btn-sm cursor-pointer" href={`/auth/login?reauth=1&next=${encodeURIComponent(urlRetour())}`} data-testid="se-reconnecter">Se reconnecter</a>}
            </div>
          )}
          <div className="flex gap-2">
            <button className="btn btn-ghost cursor-pointer" onClick={() => setEtape(exigeForte ? "forte" : "recap")}><ArrowLeft size={16} />Retour</button>
            <button className="btn btn-error cursor-pointer" disabled={envoi || mot !== motAttendu || !!bloque} title={bloque ?? (mot !== motAttendu ? `Retapez « ${motAttendu} »` : undefined)} onClick={lancer} data-testid="lancer">
              {envoi ? <Loader2 size={16} className="animate-spin" /> : <RotateCw size={16} />}{LIBELLE[mode].titre}
            </button>
          </div>
        </section>
      )}
    </div>
  );
}
