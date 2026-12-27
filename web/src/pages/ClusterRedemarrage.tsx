// Assistant pleine page de redémarrage d'un cluster : Choix → Vérifications préalables (aperçu, rien n'est écrit) → Récapitulatif
// (avec un second écran de confirmation forte au besoin) → Confirmation (mot retapé, ré-authentification récente).
// L'état du choix vit dans l'adresse (?membres=&groupes=&reprise=) : il survit à la reconnexion.
import { AlertTriangle, ArrowLeft, ArrowRight, CheckCircle2, CircleAlert, CircleHelp, Loader2, RotateCw, ShieldAlert, XCircle } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { Boxes } from "lucide-react";
import { api, ApiError } from "../api";
import { causesEchec, clustersApi, type IssueTache } from "../clustersApi";
import { useAsync } from "../hooks";
import { useFilAriane } from "../components/FilAriane";
import { PageHero, PastilleUi } from "../components/PageHero";
import type { Run, StepReport } from "../types";

type Etape = "choix" | "groupes" | "verif" | "recap" | "forte" | "confirmation";
const ETAPES: [Etape, string][] = [["choix", "Choix"], ["groupes", "Groupes optionnels"], ["verif", "Vérifications préalables"], ["recap", "Récapitulatif"], ["confirmation", "Confirmation"]];
const MOT_CONFIRMATION = "redemarrer";
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function Pas({ etape, avecGroupes }: { etape: Etape; avecGroupes: boolean }) {
  const etapes = ETAPES.filter(([k]) => avecGroupes || k !== "groupes");
  const i = etapes.findIndex(([k]) => k === (etape === "forte" ? "recap" : etape));
  return (
    <ul className="steps steps-horizontal w-full text-xs" aria-label="Étapes">
      {etapes.map(([k, l], n) => <li key={k} className={`step ${n <= i ? "step-primary" : ""}`} aria-current={n === i ? "step" : undefined}>{l}</li>)}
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
  const [choisis, setChoisis] = useState<string[] | null>(q.get("membres") ? q.get("membres")!.split(",") : null);
  const [groupes, setGroupes] = useState<string[]>(q.get("groupes") ? q.get("groupes")!.split(",").filter(Boolean) : []);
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
  // Groupes optionnels déclarés par la définition (jamais inclus par défaut), avec leurs ressources par membre.
  const groupesDef = useMemo(() => Object.entries(d?.definition.groupes_optionnels ?? {}).map(([id, g]) => {
    const ressources: { membre: string; stack: string; impact: boolean }[] = [];
    for (const [m, x] of Object.entries(d?.definition.membres ?? {})) for (const r of x.ressources) if (r.groupe === id) ressources.push({ membre: x.titre || m, stack: r.stack, impact: !!r.impact });
    return { id, titre: g.titre, description: g.description ?? null, ressources, impact: ressources.some((r) => r.impact) };
  }), [d]);
  const avecGroupes = groupesDef.length > 0;
  const groupesChoisis = groupesDef.filter((g) => groupes.includes(g.id));

  const params = (extra: Record<string, unknown> = {}) => ({
    cluster: nom, ...(partiel ? { membres } : {}), ...(groupes.length > 0 ? { groupes_optionnels: groupes } : {}), ...(reprise ? { reprise_de: reprise } : {}), ...extra,
  });
  const urlRetour = () => {
    const p = new URLSearchParams();
    if (partiel) p.set("membres", membres.join(","));
    if (groupes.length > 0) p.set("groupes", groupes.join(","));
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
  const motAttendu = MOT_CONFIRMATION;

  return (
    <div className="space-y-6">
      <PageHero icon={Boxes} titre={`Redémarrer ${d.definition.titre}`} sousTitre={reprise ? <>Reprise de la tâche <code>{reprise}</code> : les membres déjà terminés sont sautés.</> : "Un membre à la fois ; arrêt au premier échec."} />
      <Pas etape={etape} avecGroupes={avecGroupes} />
      {bloque && <div role="alert" className="alert alert-warning text-sm" data-testid="cluster-bloque"><ShieldAlert size={16} /><span>{bloque}</span></div>}

      {etape === "choix" && (
        <section className="space-y-5" data-testid="etape-choix">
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
          <div className="flex gap-2">
            <button className="btn btn-primary cursor-pointer" disabled={membres.length === 0} onClick={avecGroupes ? () => setEtape("groupes") : verifier} data-testid={avecGroupes ? "continuer-groupes" : "continuer-verif"}>{avecGroupes ? "Continuer" : "Vérifier"}<ArrowRight size={16} /></button>
            <Link className="btn btn-ghost cursor-pointer" to={retour}>Annuler</Link>
          </div>
        </section>
      )}

      {etape === "groupes" && (
        <section className="space-y-5" data-testid="etape-groupes">
          <div className="space-y-1">
            <h2 className="font-semibold">Groupes optionnels</h2>
            <p className="text-sm text-base-content/70">Par défaut, seules les ressources de base sont redémarrées. Cochez les groupes à inclure pour cette opération : ils sont redémarrés après les ressources de base de chaque membre.</p>
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            {groupesDef.map((g) => {
              const on = groupes.includes(g.id);
              const bascule = () => setGroupes(on ? groupes.filter((x) => x !== g.id) : [...groupes, g.id]);
              return (
                <div key={g.id} role="checkbox" aria-checked={on} tabIndex={0} data-groupe={g.id}
                  className={`card bg-base-100 border border-base-300 ui-carte cursor-pointer ${on ? `ui-selectionnee ${g.impact ? "ui-erreur" : "ui-ok"}` : "ui-neutre"}`}
                  onClick={bascule} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); bascule(); } }}>
                  <div className="card-body gap-2 p-4">
                    <div className="flex items-start justify-between gap-2"><h3 className="font-semibold">{g.titre}</h3><div className="flex gap-1.5">{g.impact && <PastilleUi ton="bad">Impact</PastilleUi>}<PastilleUi ton={on ? "ok" : "neutre"}>{on ? "Inclus" : "Exclu"}</PastilleUi></div></div>
                    {g.description && <p className="text-sm text-base-content/70">{g.description}</p>}
                    <ul className="text-xs text-base-content/60 space-y-0.5">{g.ressources.map((r) => <li key={`${r.membre}-${r.stack}`} className="break-words">{r.membre} · {r.stack}</li>)}</ul>
                    {g.impact && <p className="text-xs text-warning">Peut couper une fonction du cluster : confirmation forte exigée.</p>}
                  </div>
                </div>
              );
            })}
          </div>
          {partiel && groupesChoisis.some((g) => !g.ressources.some((r) => membres.some((m) => d.definition.membres[m]?.titre === r.membre))) && <p className="text-xs text-warning">Un groupe choisi n'a aucune ressource chez les membres sélectionnés : l'aperçu le refusera.</p>}
          <div className="flex gap-2">
            <button className="btn btn-ghost cursor-pointer" onClick={() => setEtape("choix")}><ArrowLeft size={16} />Retour</button>
            <button className="btn btn-primary cursor-pointer" onClick={verifier} data-testid="continuer-verif">Vérifier<ArrowRight size={16} /></button>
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
            <button className="btn btn-ghost cursor-pointer" onClick={() => setEtape(avecGroupes ? "groupes" : "choix")}><ArrowLeft size={16} />Modifier le choix</button>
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
          <p className="text-sm text-base-content/70" data-testid="recap-groupes">{groupesChoisis.length > 0 ? <>Groupes optionnels inclus : {groupesChoisis.map((g) => g.titre).join(", ")}.</> : avecGroupes ? "Aucun groupe optionnel inclus : ressources de base seulement." : null}</p>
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
              {envoi ? <Loader2 size={16} className="animate-spin" /> : <RotateCw size={16} />}Redémarrer
            </button>
          </div>
        </section>
      )}
    </div>
  );
}
