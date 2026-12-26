// Page Applications : applications enregistrées dans ressources.yaml dont la version (tag) se change depuis l'interface.
// Chaque carte est reliée au diagramme (même ressource Coolify : état, domaines, lien vers la stack). Le changement est une tâche
// (`deploiement`, POST /api/tasks) : elle se retrouve avec ses traces dans l'historique. L'état courant vient de la tâche
// `applications-lecture`, le dernier changement de la recherche de tâches (GET /api/tasks) : plus de route /api/applications.
import { AppWindow, ExternalLink, GitBranch, Globe, Lock, Network, PackageOpen, Rocket, Search, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { api, ApiError } from "../api";
import { StatusBadge } from "../components/Badges";
import { Debloquer } from "../components/Debloquer";
import { EtatVide, PageHero, SECTION } from "../components/PageHero";
import StackIcon from "../components/StackIcon";
import { StateDot } from "../diagram/nodes";
import { STATE_STYLE, stackOf } from "../diagram/status";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import type { Application, ApplicationsView, DiagramStatus, DiagramView, Me, ResourceStatus } from "../types";

/** Contrôle côté navigateur du motif ancré de la ressource ; le serveur reste l'autorité (un motif non transposable n'est pas contrôlé ici). */
function matches(motif: string, value: string): boolean {
  try { return new RegExp(motif).test(value); } catch { return true; }
}

function ChangeVersion({ app, canDeploy, busy }: { app: Application; canDeploy: boolean; busy: boolean }) {
  const nav = useNavigate();
  const dialog = useRef<HTMLDialogElement>(null);
  const [value, setValue] = useState("");
  const [error, setError] = useState<string>();
  const [sending, setSending] = useState(false);
  const v = value.trim();
  const invalid = v !== "" && !matches(app.motif, v);
  const same = v !== "" && v === app.valeur_courante;
  const tip = !canDeploy ? "Rôle opérateur requis" : busy ? "Un déploiement est déjà en cours" : undefined;

  const open = () => { setValue(""); setError(undefined); dialog.current?.showModal(); };
  const submit = async () => {
    setSending(true); setError(undefined);
    try {
      const { id } = await api.submitTask("deploiement", { ressource: app.alias, valeur: v });
      nav(`/runs/${id}`);
    } catch (e) { setError(e instanceof ApiError ? e.message : (e as Error).message); }
    finally { setSending(false); }
  };

  return (
    <>
      <span className={tip ? "tooltip tooltip-left" : ""} data-tip={tip}>
        <button className="btn btn-primary btn-sm" disabled={!canDeploy || busy} onClick={open} data-testid={`changer-${app.alias}`}><Rocket size={15} /> Changer de version</button>
      </span>
      <dialog ref={dialog} className="modal" data-testid={`dialogue-${app.alias}`}>
        <form method="dialog" className="modal-box" onSubmit={(e) => { e.preventDefault(); if (v && !invalid && !sending) void submit(); }}>
          <h3 className="font-semibold text-lg">Déployer {app.alias}</h3>
          <p className="text-sm text-base-content/70 mt-1">
            Écrit la variable <code>{app.variable}</code> dans Coolify puis déclenche le déploiement.
            {app.valeur_courante && <> Version actuelle : <code>{app.valeur_courante}</code>.</>}
          </p>
          <label className="form-control mt-4 block">
            <span className="label-text text-sm">Nouvelle valeur</span>
            <input className={`input input-bordered w-full mt-1 font-mono ${invalid ? "input-error" : ""}`} value={value} onChange={(e) => setValue(e.target.value)}
              autoFocus spellCheck={false} placeholder="ex. 1.4.2" data-testid="nouvelle-valeur" aria-invalid={invalid} />
            <span className={`text-xs mt-1 block ${invalid ? "text-error" : "text-base-content/60"}`}>Motif accepté : <code>{app.motif}</code></span>
          </label>
          {same && <div className="text-xs text-warning mt-2">C'est déjà la version actuelle : le déploiement relancera simplement l'application.</div>}
          {error && <div role="alert" className="alert alert-error mt-3 text-sm" data-testid="erreur-deploiement">{error}</div>}
          <div className="modal-action">
            <button type="button" className="btn btn-ghost" onClick={() => dialog.current?.close()}>Annuler</button>
            <button type="submit" className="btn btn-primary" disabled={!v || invalid || sending} data-testid="confirmer-deploiement">
              {sending ? <span className="loading loading-spinner loading-sm" /> : <Rocket size={15} />} Déployer
            </button>
          </div>
        </form>
        <form method="dialog" className="modal-backdrop"><button aria-label="Fermer">fermer</button></form>
      </dialog>
    </>
  );
}

interface Linked { stack: string | null; resource: ResourceStatus | null }

function Card({ app, canDeploy, linked }: { app: Application; canDeploy: boolean; linked: Linked }) {
  const last = app.dernier;
  const busy = last?.statut === "running" || !!app.verrou;
  const lock = app.verrou;
  const r = linked.resource;
  const state = r?.state;
  const domains = (r?.exposures ?? []).slice(0, 3);
  return (
    <article className={`card bg-base-100 border border-base-300 ui-carte ui-entree ${lock ? "ui-examiner" : state === "running" ? "ui-ok" : state === "degraded" ? "ui-examiner" : state === "stopped" ? "ui-erreur" : "ui-neutre"}`} data-testid={`app-${app.alias}`}>
      <div className="card-body gap-3 p-5">
        <header className="flex items-start gap-3">
          <span className="grid place-items-center size-10 rounded-xl bg-base-200 shrink-0"><StackIcon stack={linked.stack ?? app.alias} server={app.serveur} size={22} /></span>
          <div className="min-w-0 flex-1">
            <h2 className="font-semibold leading-tight truncate">{app.alias}</h2>
            <div className="text-xs text-base-content/60 truncate">{linked.stack ?? "stack non reliée"} · {app.serveur}</div>
          </div>
          <span className="inline-flex items-center gap-1.5 text-xs text-base-content/70 shrink-0" data-testid="etat" data-state={state ?? "unknown"}>
            <StateDot state={state} />{STATE_STYLE[state ?? "unknown"].label}
          </span>
        </header>

        <div className="rounded-lg bg-base-200/70 px-4 py-3">
          <div className="text-[11px] uppercase tracking-wide text-base-content/50">Version déployée</div>
          {app.valeur_courante
            ? <div className="font-mono text-2xl font-semibold truncate" data-testid="valeur-courante" title={app.valeur_courante}>{app.valeur_courante}</div>
            : <div className="text-base-content/50">inconnue</div>}
          <div className="text-[11px] text-base-content/50 font-mono">{app.variable}</div>
          {app.erreur && <div className="text-xs text-warning flex items-center gap-1 mt-1"><TriangleAlert size={12} />{app.erreur}</div>}
        </div>

        {domains.length > 0 && (
          <div className="flex flex-wrap gap-x-3 gap-y-1">
            {domains.map((d) => <a key={d.url} className="link link-hover text-xs inline-flex items-center gap-1" href={d.url} target="_blank" rel="noreferrer"><Globe size={12} />{d.url.replace(/^https?:\/\//, "")}</a>)}
          </div>
        )}

        {lock && (
          <div role="status" className="rounded-lg border border-warning/60 bg-warning/10 px-3 py-2 text-sm space-y-2" data-testid="verrou">
            <div className="flex items-start gap-2">
              <Lock size={15} className="mt-0.5 shrink-0 text-warning" />
              <div className="min-w-0">
                <div className="font-medium">Un déploiement tient le verrou</div>
                <div className="text-xs text-base-content/70">
                  Depuis {fmtDate(lock.depuis)}, lancé par {lock.acteur}
                  {lock.tache ? <> · <Link className="link link-primary" to={`/runs/${lock.tache}`} data-testid="verrou-tache">tâche {lock.tache}</Link></> : <> · déploiement {lock.deploiement}</>}
                </div>
              </div>
            </div>
            <div className="flex justify-end"><Debloquer alias={app.alias} canUnlock={canDeploy} holder={lock.tache ? `la tâche ${lock.tache}` : `le déploiement ${lock.deploiement}`} /></div>
          </div>
        )}

        <div className="text-sm">
          {last ? (
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <StatusBadge status={last.statut} />{last.valeur && <code>{last.valeur}</code>}
              <span className="text-xs text-base-content/60">{fmtDate(last.debut)} · {last.acteur}</span>
              <Link className="link link-primary text-xs" to={`/runs/${last.id}`}>exécution</Link>
            </div>
          ) : <span className="text-xs text-base-content/50">Aucun changement lancé depuis l'interface.</span>}
        </div>

        <footer className="card-actions items-center justify-between pt-1 border-t border-base-300 mt-auto">
          <div className="flex flex-wrap gap-x-3 gap-y-1 text-xs pt-2">
            {linked.stack && <Link className="link link-hover inline-flex items-center gap-1" to={`/diagramme?focus=${encodeURIComponent(linked.stack)}`} data-testid="lien-diagramme"><Network size={12} />Diagramme</Link>}
            {app.coolify_url && <a className="link link-hover inline-flex items-center gap-1" href={app.coolify_url} target="_blank" rel="noreferrer"><ExternalLink size={12} />Coolify</a>}
            {app.depots.map((d) => <a key={d.nom} className="link link-hover inline-flex items-center gap-1" href={d.url} target="_blank" rel="noreferrer"><GitBranch size={12} />{d.nom}</a>)}
          </div>
          <div className="pt-2"><ChangeVersion app={app} canDeploy={canDeploy} busy={busy} /></div>
        </footer>
      </div>
    </article>
  );
}

export default function Applications({ me }: { me: Me }) {
  // État courant : tâche `applications-lecture` ; historique des changements : recherche de tâches `deploiement`.
  const read = useAsync(api.applicationsRead, []);
  const hist = useAsync(api.deployments, [], (d) => (d?.some((t) => t.status === "running") ? 3000 : null));
  const busyNow = !!hist.data?.some((t) => t.status === "running");
  const wasBusy = useRef(false);
  // Un déploiement qui se termine change la version déployée : relire l'état courant.
  useEffect(() => { if (wasBusy.current && !busyNow) void read.reload(); wasBusy.current = busyNow; }, [busyNow]); // eslint-disable-line react-hooks/exhaustive-deps
  const v = useMemo(() => {
    if (read.data === undefined) return { data: undefined, error: read.error };
    const apps: Application[] = read.data.applications.map((a) => {
      const t = hist.data?.find((x) => x.params?.ressource === a.alias);
      return { ...a, dernier: t ? { id: t.id, statut: t.status, valeur: t.params?.valeur ?? null, acteur: t.trigger.actor, debut: t.started_at, fin: t.finished_at, resume: t.summary } : null };
    });
    const data: ApplicationsView = { actif: read.data.actif, raison: read.data.raison, peut_deployer: me.role === "operator", applications: apps };
    return { data, error: read.error };
  }, [read.data, read.error, hist.data, me.role]);
  // Le diagramme et l'état Coolify sont facultatifs : sans eux, les cartes restent utilisables (stack non reliée, état inconnu).
  const diagram = useAsync<DiagramView | null>(() => api.diagram().catch(() => null), []);
  const status = useAsync<DiagramStatus | null>(() => api.diagramStatus().catch(() => null), []);
  const [q, setQ] = useState("");

  const link = (a: Application): Linked => {
    const resource = status.data?.resources.find((r) => r.uuid === a.uuid) ?? null;
    const node = Object.values(diagram.data?.catalog.nodes ?? {}).find((n) => n.link?.uuid === a.uuid);
    const path = resource?.path ?? node?.path;
    return { stack: path ? stackOf(path) : null, resource };
  };
  const groups = useMemo(() => {
    const n = q.trim().toLowerCase();
    const by = new Map<string, Application[]>();
    for (const a of v.data?.applications ?? []) {
      if (n && !`${a.alias} ${a.valeur_courante ?? ""} ${a.depots.map((d) => d.nom).join(" ")}`.toLowerCase().includes(n)) continue;
      by.set(a.serveur, [...(by.get(a.serveur) ?? []), a]);
    }
    return [...by.entries()].sort(([x], [y]) => x.localeCompare(y));
  }, [v.data, q]);

  if (v.error) return <div role="alert" className="alert alert-error">{v.error.message}</div>;
  if (!v.data) return <span className="loading loading-spinner" />;
  const canDeploy = v.data.peut_deployer && me.role === "operator";
  return (
    <div className="space-y-6">
      <PageHero icon={AppWindow} titre="Applications" chemin={[{ label: SECTION.deploiement }, { label: "Applications" }]} sousTitre="Déployables par changement de version. Chaque déploiement est une tâche, avec ses traces et son rapport."
        actions={v.data.actif ? (
          <label className="input input-sm input-bordered flex items-center gap-2 w-64">
            <Search size={14} className="opacity-60" /><input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filtrer (nom, version, dépôt)" aria-label="Filtrer les applications" />
          </label>
        ) : undefined} />
      {!v.data.actif ? (
        <EtatVide icon={PackageOpen} titre="Aucune application" testId="applications-inactives">{v.data.raison ?? <><code>ressources.yaml</code> est absent du dépôt cloud-infra lu par ce service.</>}</EtatVide>
      ) : v.data.applications.length === 0 ? (
        <EtatVide icon={PackageOpen} titre="Aucune application enregistrée" />
      ) : groups.length === 0 ? (
        <EtatVide icon={Search} titre="Aucune application ne correspond au filtre" />
      ) : groups.map(([server, apps]) => (
        <section key={server} className="space-y-3">
          <h2 className="text-sm font-medium uppercase tracking-wide text-base-content/60">{server} <span className="text-base-content/40">· {apps.length}</span></h2>
          <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
            {apps.map((a) => <Card key={a.alias} app={a} canDeploy={canDeploy} linked={link(a)} />)}
          </div>
        </section>
      ))}
    </div>
  );
}
