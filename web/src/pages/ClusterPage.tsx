// Page d'un cluster : une carte par membre (ressources, contrôles, version), état global, dernières opérations, accès à l'assistant.
// Les boutons d'action sont des liens vers l'assistant pleine page ; ils sont désactivés avec leur explication quand ils sont refusés.
import { AlertTriangle, Box, CheckCircle2, CircleHelp, Database, ExternalLink, Layers, Loader2, RefreshCw, RotateCw, Server, XCircle } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { Boxes } from "lucide-react";
import { ETAT_GLOBAL, MODE_ECRITURE, clustersApi, type ControleEvalue, type DetailCluster, type MembreCluster, type RessourceLiee, type SurveillanceCluster } from "../clustersApi";
import { fmtDate, fmtTime } from "../format";
import { useAsync } from "../hooks";
import { useFilAriane } from "../components/FilAriane";
import { EtatVide, PageHero, PastilleUi } from "../components/PageHero";
import { StatusBadge } from "../components/Badges";
import type { RunStatus } from "../types";
import { useParams } from "react-router-dom";
import { ErreurChargement } from "../components/PageErreur";

function Controle({ c }: { c: ControleEvalue }) {
  const Icone = c.etat === "ok" ? CheckCircle2 : c.etat === "ko" ? XCircle : CircleHelp;
  const ton = c.etat === "ok" ? "text-success" : c.etat === "ko" ? "text-error" : "text-warning";
  return (
    <li className="flex items-start gap-2 text-sm">
      <Icone size={15} className={`mt-0.5 shrink-0 ${ton}`} aria-hidden />
      <span className="min-w-0 break-words">{c.libelle}{c.etat !== "ok" && <span className="text-base-content/60"> : {c.cause}</span>}</span>
    </li>
  );
}

function CarteMembre({ m, res }: { m: MembreCluster; res: Record<string, RessourceLiee> }) {
  const ton = m.sain ? "ui-ok" : m.injoignable ? "ui-examiner" : "ui-erreur";
  return (
    <article className={`card bg-base-100 border border-base-300 ui-carte ui-statique ui-entree ${ton}`} data-membre={m.id}>
      <div className="card-body gap-3 p-4">
        <div className="flex items-start justify-between gap-2">
          <h3 className="font-semibold flex items-center gap-2 min-w-0"><Server size={16} className="shrink-0 text-base-content/60" /><span className="truncate">{m.titre}</span></h3>
          <PastilleUi ton={m.sain ? "ok" : m.injoignable ? "warn" : "bad"}>{m.sain ? "Sain" : m.injoignable ? "Injoignable" : "Défaillant"}</PastilleUi>
        </div>
        <ul className="space-y-1">
          {m.etat.controles.map((c, i) => <Controle key={i} c={c} />)}
          {m.etat.groupe && <Controle c={m.etat.groupe} />}
        </ul>
        {m.ressources.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {m.ressources.map((r) => {
              const url = res[r.stack]?.lien ?? undefined;
              const contenu = <>{r.stack}{r.groupe ? ` (groupe ${r.groupe})` : ""} · {r.statut}</>;
              return url
                ? <a key={r.stack} className="ui-pastille cursor-pointer" data-ton="neutre" href={url} target="_blank" rel="noreferrer">{contenu}</a>
                : <span key={r.stack} className="ui-pastille" data-ton="neutre">{contenu}</span>;
            })}
          </div>
        )}
        {(m.etat.version || m.etat.commit) && <p className="text-xs text-base-content/60">{m.etat.version && <>version {m.etat.version}</>}{m.etat.commit && <> · commit {m.etat.commit.slice(0, 8)}</>}</p>}
      </div>
    </article>
  );
}

/** Une ressource : icône selon son rôle, nom de la stack, serveur, lien vers Coolify ou motif clair de son absence. */
function LigneRessource({ stack, role, impact, r }: { stack: string; role: string; impact?: string | null; r?: RessourceLiee }) {
  const Icone = role === "donnees" ? Database : Box;
  const nom = stack.split("/").slice(1).join("/") || stack;
  return (
    <li className="flex items-start gap-2 text-sm" data-ressource={stack}>
      <Icone size={15} className="mt-0.5 shrink-0 text-base-content/60" aria-hidden />
      <span className="min-w-0 flex-1">
        <span className="font-medium break-words">{nom}</span>
        <span className="text-base-content/60"> · {r?.serveur ?? stack.split("/")[0]}{r?.equipe ? ` · équipe ${r.equipe.toLowerCase()}` : ""}</span>
        {impact && <span className="ml-1"><PastilleUi ton="bad">Impact : {impact}</PastilleUi></span>}
        <br />
        {r?.lien
          ? <a className="link inline-flex items-center gap-1 text-xs" href={r.lien} target="_blank" rel="noreferrer">Ouvrir dans Coolify <ExternalLink size={11} aria-hidden /></a>
          : <span className={`text-xs ${r?.motif_code === "sans_liaison" || !r ? "text-warning" : "text-base-content/60"}`} data-testid="sans-lien" data-motif={r?.motif_code ?? "inconnu"}>
              {r?.motif_sans_lien ?? "Le deployer n'a pas renvoyé la liaison de cette ressource (service plus ancien que cette page : le mettre à jour)."}
            </span>}
      </span>
    </li>
  );
}

/** Ressources de base et groupes optionnels, avec leurs ressources par membre : montre ce qu'un redémarrage touche par défaut et ce qu'un groupe ajoute. */
function Groupes({ d }: { d: DetailCluster }) {
  const def = d.definition;
  const membres = Object.entries(def.membres);
  const groupes = Object.entries(def.groupes_optionnels ?? {});
  const parMembre = (filtre: (g: string | null | undefined) => boolean) => membres
    .map(([id, m]) => ({ id, titre: m.titre || id, rs: m.ressources.filter((r) => filtre(r.groupe)) }))
    .filter((x) => x.rs.length > 0);
  const Bloc = ({ blocs }: { blocs: ReturnType<typeof parMembre> }) => (
    <div className="space-y-2">
      {blocs.map((b) => (
        <div key={b.id}>
          <p className="text-xs font-medium uppercase tracking-wide text-base-content/60">{b.titre}</p>
          <ul className="space-y-1.5">{b.rs.map((r) => <LigneRessource key={r.stack} stack={r.stack} role={r.role} impact={r.impact} r={d.ressources?.[r.stack]} />)}</ul>
        </div>
      ))}
    </div>
  );
  return (
    <section className="space-y-3" aria-label="Ressources et groupes optionnels" data-testid="groupes-cluster">
      <h2 className="text-lg font-semibold">Ressources et groupes optionnels</h2>
      <p className="text-sm text-base-content/70">Un redémarrage touche les ressources de base de chaque membre. Les groupes optionnels sont exclus par défaut : ils sont ajoutés à la demande, à chaque opération.</p>
      <div className="grid gap-4 md:grid-cols-2">
        <article className="card bg-base-100 border border-base-300 ui-carte ui-statique ui-ok" data-groupe="base">
          <div className="card-body gap-3 p-4">
            <div className="flex items-start justify-between gap-2"><h3 className="font-semibold flex items-center gap-2"><Layers size={16} className="text-base-content/60" />Ressources de base</h3><PastilleUi ton="ok">Toujours incluses</PastilleUi></div>
            <Bloc blocs={parMembre((g) => !g)} />
          </div>
        </article>
        {groupes.map(([id, g]) => {
          const blocs = parMembre((x) => x === id);
          const impact = blocs.some((b) => b.rs.some((r) => r.impact));
          return (
            <article key={id} className={`card bg-base-100 border border-base-300 ui-carte ui-statique ${impact ? "ui-examiner" : "ui-neutre"}`} data-groupe={id}>
              <div className="card-body gap-3 p-4">
                <div className="flex items-start justify-between gap-2">
                  <h3 className="font-semibold flex items-center gap-2 min-w-0"><Layers size={16} className="shrink-0 text-base-content/60" /><span className="truncate">{g.titre}</span></h3>
                  <div className="flex shrink-0 gap-1.5">{impact && <PastilleUi ton="bad">Impact</PastilleUi>}<PastilleUi ton="neutre">Exclu par défaut</PastilleUi></div>
                </div>
                {g.description && <p className="text-sm text-base-content/70">{g.description}</p>}
                <Bloc blocs={blocs} />
              </div>
            </article>
          );
        })}
      </div>
      {groupes.length === 0 && <p className="text-sm text-base-content/60" data-testid="aucun-groupe">Ce cluster ne déclare aucun groupe optionnel.</p>}
    </section>
  );
}

/** Explique pourquoi une action est indisponible (null : disponible). */
function indisponible(d: DetailCluster): string | null {
  if (d.mode_ecriture === "off") return "Les clusters sont désactivés sur ce service.";
  if (d.mode_ecriture === "lecture") return "Mode lecture : l'état et l'aperçu fonctionnent, le redémarrage est désactivé (DEPLOYER_CLUSTER_MODE=ecriture).";
  if (!d.peut_lancer) return d.raison_refus ?? "Réservé aux administrateurs de ce cluster.";
  if (d.en_operation) return "Une opération est déjà en cours sur ce cluster.";
  return null;
}

const ACTIONS: Record<string, string> = { "cluster.demarrage": "Démarrage", "cluster.membre": "Membre", "cluster.fin": "Fin", "cluster.surveillance": "Surveillance" };

/** Surveillance après une opération réussie : relectures périodiques (lecture seule), historique et alerte si un contrôle échoue. */
function Surveillance({ s }: { s: SurveillanceCluster }) {
  return (
    <section className="space-y-3" aria-label="Surveillance" data-testid="surveillance">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-lg font-semibold">Surveillance</h2>
        <PastilleUi ton={s.alerte ? "bad" : s.active ? "ok" : "neutre"}>{s.alerte ? "Alerte" : s.active ? "En cours" : "Terminée"}</PastilleUi>
        <span className="text-xs text-base-content/60">
          toutes les {s.intervalle_min} min pendant {s.duree_min} min · depuis {fmtDate(s.debut)}
          {s.active && s.prochaine && <> · prochaine à {fmtTime(s.prochaine)}</>}
          {s.arret && <> · {s.arret}</>}
        </span>
      </div>
      {s.alerte && <div role="alert" className="alert alert-warning text-sm" data-testid="alerte-surveillance"><AlertTriangle size={16} /><span>La dernière relecture a échoué : {s.historique.find((v) => !v.ignoree)?.resume}. Aucun redémarrage automatique : décidez de l'action.</span></div>}
      <div className="grid gap-2 md:grid-cols-2">
        {s.historique.slice(0, 12).map((v, i) => (
          <article key={`${v.at}-${i}`} className={`card bg-base-100 border border-base-300 ui-carte ui-statique ${v.ignoree ? "ui-neutre" : v.ok ? "ui-ok" : "ui-erreur"}`}>
            <div className="card-body gap-0.5 p-3 text-sm">
              <div className="flex items-center justify-between gap-2"><span className="font-medium">{v.resume}</span><span className="text-xs text-base-content/60">{fmtTime(v.at)}</span></div>
              {v.causes.length > 0 && <ul className="text-xs text-base-content/70 list-disc pl-4">{v.causes.map((c, j) => <li key={j} className="break-words">{c}</li>)}</ul>}
            </div>
          </article>
        ))}
      </div>
    </section>
  );
}

/** Journal d'audit des opérations sur ce cluster (administrateur) : entrées chaînées, état de la chaîne. */
function Audit({ nom }: { nom: string }) {
  const a = useAsync(clustersApi.audit, [nom]);
  const entrees = (a.data?.entrees ?? []).filter((e) => e.realm === nom);
  return (
    <section className="space-y-3" aria-label="Audit" data-testid="audit-cluster">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-lg font-semibold">Audit</h2>
        {a.data && <PastilleUi ton={a.data.chaine.intacte ? "ok" : "bad"}>{a.data.chaine.intacte ? "Chaîne intacte" : `Chaîne altérée à l'entrée ${a.data.chaine.premiere_alteree}`}</PastilleUi>}
      </div>
      {a.error && <p className="text-sm text-base-content/60">{a.error.message}</p>}
      {a.data && entrees.length === 0 && <p className="text-sm text-base-content/60">Aucune entrée.</p>}
      <div className="grid gap-2 md:grid-cols-2">
        {entrees.slice(0, 20).map((e) => (
          <article key={e.id} className={`card bg-base-100 border border-base-300 ui-carte ui-statique ${e.resultat === "ok" ? "ui-ok" : "ui-erreur"}`}>
            <div className="card-body gap-0.5 p-3 text-sm">
              <div className="flex items-center justify-between gap-2"><span className="font-medium">{ACTIONS[e.action] ?? e.action}{e.client_id && ` · ${e.client_id}`}</span><span className="text-xs text-base-content/60">{fmtDate(e.at)}</span></div>
              <p className="break-words">{e.diff_redige}</p>
              <p className="text-xs text-base-content/60">{e.acteur} · {e.resultat}{e.plan && <> · <Link className="link" to={`/runs/${e.plan}`}>tâche</Link></>}</p>
            </div>
          </article>
        ))}
      </div>
    </section>
  );
}

export default function ClusterPage() {
  const { nom = "" } = useParams();
  const detail = useAsync(() => clustersApi.detail(nom), [nom], (v) => (v?.en_operation ? 4000 : 15000));
  const d = detail.data;
  useFilAriane(d?.definition.titre);
  const [lecture, setLecture] = useState<"idle" | "en_cours" | string>("idle");
  const lire = async () => {
    setLecture("en_cours");
    try { await clustersApi.lire(nom); setLecture("idle"); detail.reload(); } catch (e) { setLecture((e as Error).message); }
  };
  if (detail.error && !d) return <ErreurChargement erreur={detail.error} reload={detail.reload} />;
  if (!d) return <div className="grid place-items-center py-10"><span className="loading loading-spinner loading-lg" /></div>;
  const e = d.etat;
  const etat = ETAT_GLOBAL[d.en_operation ? "enoperation" : !e || e.perime ? "inconnu" : e.etat];
  const raison = indisponible(d);
  const base = `/clusters/${encodeURIComponent(nom)}/redemarrage`;
  const action = raison
    ? <button className="btn btn-sm btn-outline" disabled title={raison} data-action="redemarrer">Redémarrer</button>
    : <Link className="btn btn-sm btn-primary cursor-pointer" to={base} data-action="redemarrer">Redémarrer</Link>;
  return (
    <div className="space-y-6">
      <PageHero icon={Boxes} titre={d.definition.titre}
        sousTitre={<span className="inline-flex flex-wrap items-center gap-2"><PastilleUi ton={etat.ton}>{etat.label}</PastilleUi><span>{MODE_ECRITURE[d.mode_ecriture]}</span>{e && <span>· lu à {fmtTime(e.lu_a)}</span>}</span>}
        actions={<>
          <button className="btn btn-sm btn-ghost cursor-pointer" onClick={lire} disabled={lecture === "en_cours"}>{lecture === "en_cours" ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />} Lire l'état</button>
          {action}
        </>} />
      {raison && <p className="text-sm text-base-content/70" data-testid="raison-indisponible">{raison}</p>}
      {lecture !== "idle" && lecture !== "en_cours" && <div role="alert" className="alert alert-error text-sm">{lecture}</div>}
      {detail.error && <div role="alert" className="alert alert-warning text-sm">Actualisation de la page impossible : {detail.error.message}</div>}
      {d.lecture_en_echec && <div role="alert" className="alert alert-warning text-sm">La dernière lecture automatique a échoué. Consultez les journaux du service ou relancez « Lire l'état ».</div>}
      {e?.perime && <div role="alert" className="alert alert-warning text-sm">La dernière mesure est périmée ; une nouvelle lecture est nécessaire.</div>}
      {d.en_operation && (
        <div role="alert" className="alert alert-info text-sm">
          <Loader2 size={16} className="animate-spin" />
          <span>Redémarrage en cours depuis {fmtTime(d.en_operation.depuis)}{d.en_operation.groupes_optionnels?.length > 0 ? ` (groupes optionnels : ${d.en_operation.groupes_optionnels.join(", ")})` : ""}. <Link className="link" to={`/runs/${d.en_operation.run_id}`}>Suivre la tâche</Link></span>
        </div>
      )}
      {d.surveillance?.alerte && <div role="alert" className="alert alert-error text-sm"><AlertTriangle size={16} /><span>Surveillance : un contrôle échoue depuis la dernière relecture ({fmtTime(d.surveillance.historique[0]?.at ?? d.surveillance.debut)}).</span></div>}
      {e?.alerte && <div role="alert" className="alert alert-warning text-sm"><AlertTriangle size={16} /><span>{e.alerte}</span></div>}
      {!e && <EtatVide icon={RotateCw} titre="État non lu">La première lecture automatique n'est pas encore disponible. « Lire l'état » interroge Coolify et les contrôles du cluster (lecture seule).</EtatVide>}
      {e && (
        <section className="space-y-3" aria-label="Membres">
          <h2 className="text-lg font-semibold">Membres{e.taille_groupe !== null && <span className="text-sm font-normal text-base-content/60"> · groupe : {e.taille_groupe} nœud{e.taille_groupe > 1 ? "s" : ""}</span>}</h2>
          <div className="grid gap-4 md:grid-cols-2">{e.membres.map((m) => <CarteMembre key={m.id} m={m} res={d.ressources ?? {}} />)}</div>
        </section>
      )}
      <Groupes d={d} />
      {d.surveillance && <Surveillance s={d.surveillance} />}
      <section className="space-y-3" aria-label="Dernières opérations">
        <h2 className="text-lg font-semibold">Dernières opérations</h2>
        {d.derniers.length === 0 && <p className="text-sm text-base-content/60">Aucune opération enregistrée.</p>}
        <div className="grid gap-3 md:grid-cols-2">
          {d.derniers.map((o) => (
            <Link key={o.id} to={`/runs/${o.id}`} className="card bg-base-100 border border-base-300 ui-carte ui-neutre cursor-pointer" data-run={o.id}>
              <div className="card-body gap-1 p-4">
                <div className="flex items-center justify-between gap-2">
                  <span className="font-medium">{o.apercu ? "Aperçu" : "Redémarrage"}</span>
                  <StatusBadge status={o.statut as RunStatus} />
                </div>
                <p className="text-xs text-base-content/60">{fmtDate(o.debut)} · {o.acteur}</p>
                {o.resume && <p className="text-sm break-words">{o.resume}</p>}
                {o.reprenable && <p className="text-xs text-warning">Peut être reprise.</p>}
              </div>
            </Link>
          ))}
        </div>
      </section>
      {d.peut_lancer && <Audit nom={nom} />}
    </div>
  );
}
