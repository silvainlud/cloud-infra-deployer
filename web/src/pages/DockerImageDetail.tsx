import Avertissements from "../components/Avertissements";
import { AlertTriangle, ArrowRight, FolderGit2, GitCommitHorizontal, History, RefreshCw, ShieldAlert, ShieldCheck, Tag } from "lucide-react";
import { useState } from "react";
import { useParams } from "react-router-dom";
import { api } from "../api";
import { useFilAriane } from "../components/FilAriane";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { DockerImageDetail as Detail, ScanSlot, VulnSeverity } from "../types";
import { ageFr, dateFr, EtatBadge, GRAVITE, GRAVITE_LABEL, ImageLogo, POLITIQUE, SOURCE_AGE, StatutImage } from "./dockerImagesShared";

function Bloc({ titre, icon: Icon, children, testId }: { titre: string; icon: typeof Tag; children: React.ReactNode; testId?: string }) {
  return (
    <section className="rounded-box border border-base-300 bg-base-100" data-testid={testId}>
      <h2 className="rounded-t-box flex items-center gap-2 px-4 py-2.5 bg-base-200/50 border-b border-base-300 font-semibold"><Icon size={16} className="text-base-content/60" />{titre}</h2>
      <div className="p-4 space-y-2">{children}</div>
    </section>
  );
}

function Tuile({ titre, children, pied }: { titre: string; children: React.ReactNode; pied?: React.ReactNode }) {
  return (
    <div className="rounded-box border border-base-300 bg-base-100 px-4 py-3 min-w-0">
      <div className="text-xs uppercase tracking-wide text-base-content/55">{titre}</div>
      <div className="mt-1 min-w-0">{children}</div>
      {pied && <div className="mt-1 text-xs text-base-content/60">{pied}</div>}
    </div>
  );
}

const tag = "badge badge-lg h-auto min-h-6 max-w-full whitespace-normal break-all py-1 font-mono text-xs";

const TON: Record<VulnSeverity, { barre: string; point: string; bord: string }> = {
  critical: { barre: "bg-error", point: "bg-error", bord: "border-l-error" },
  high: { barre: "bg-error/60", point: "bg-error/60", bord: "border-l-error/60" },
  medium: { barre: "bg-warning", point: "bg-warning", bord: "border-l-warning" },
  low: { barre: "bg-info", point: "bg-info", bord: "border-l-info" },
  unknown: { barre: "bg-base-300", point: "bg-base-300", bord: "border-l-base-300" },
};

function Puce({ children }: { children: React.ReactNode }) {
  return <span className="inline-flex items-center gap-1 rounded-full bg-base-200 px-2 py-0.5 text-xs text-base-content/70">{children}</span>;
}

function Analyse({ slot, titre }: { slot: ScanSlot; titre: string }) {
  const [seulementCorrigees, setSeulementCorrigees] = useState(false);
  const report = slot.report.result;
  const toutes = report?.vulnerabilities ?? [];
  const visibles = seulementCorrigees ? toutes.filter((v) => v.fixed_version) : toutes;
  const total = toutes.length;
  const corrigeables = toutes.filter((v) => v.fixed_version).length;
  return (
    <div className="space-y-3" data-testid="analyse">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-semibold">{titre}</span>
        <code className="text-xs text-base-content/70 break-all">{slot.reference}</code>
        <EtatBadge state={slot.report.state} />
      </div>
      {!slot.enabled && <div className="text-sm text-base-content/60">Analyse désactivée pour cette image.</div>}
      {slot.unavailable_reason && <div role="alert" className="alert text-sm py-2"><AlertTriangle size={15} />{slot.unavailable_reason}</div>}
      {slot.identification.error && <div role="alert" className="alert alert-error text-sm py-2">Identification : {slot.identification.error.message}</div>}
      {slot.report.error && <div role="alert" className="alert alert-error text-sm py-2">Analyse : {slot.report.error.message}</div>}
      {slot.image && <div className="flex flex-wrap gap-1.5"><Puce>{slot.image.platform}</Puce><Puce><span className="font-mono">{slot.image.digest.slice(0, 19)}…</span></Puce></div>}
      {report && (
        <>
          <div className="flex flex-wrap gap-1.5">
            <Puce>Méthode {report.method === "sbom" ? "SBOM" : "image"}</Puce>
            <Puce>{dateFr(report.scanned_at)}</Puce>
            {report.db_version && <Puce>base Trivy v{report.db_version}</Puce>}
            <Avertissements messages={report.warnings} titre="Réserve sur l'analyse" />
          </div>
          {total === 0 ? (
            <div className="flex items-center gap-3 rounded-box bg-success/10 px-4 py-3 text-success"><ShieldCheck size={22} /><div><div className="font-semibold">Aucune vulnérabilité connue</div><div className="text-xs opacity-80">au moment de l'analyse</div></div></div>
          ) : (
            <>
              <div className="space-y-2">
                <div className="flex h-2.5 w-full overflow-hidden rounded-full bg-base-200" role="img" aria-label="Répartition par gravité">
                  {GRAVITE.map((g) => { const n = toutes.filter((v) => v.severity === g).length; return n ? <div key={g} className={TON[g].barre} style={{ width: `${(n / total) * 100}%` }} title={`${n} ${GRAVITE_LABEL[g]}`} /> : null; })}
                </div>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm">
                  {GRAVITE.map((g) => { const n = toutes.filter((v) => v.severity === g).length; return n ? <span key={g} className="inline-flex items-center gap-1.5"><span className={`size-2.5 rounded-full ${TON[g].point}`} /><b>{n}</b> {GRAVITE_LABEL[g]}{n > 1 ? "s" : ""}</span> : null; })}
                  <span className="ml-auto text-xs text-base-content/60">{corrigeables} sur {total} avec un correctif</span>
                </div>
              </div>
              <label className="label cursor-pointer justify-start gap-2 py-0 w-fit"><input type="checkbox" className="toggle toggle-xs" checked={seulementCorrigees} onChange={(ev) => setSeulementCorrigees(ev.target.checked)} /><span className="text-xs">Seulement celles avec un correctif</span></label>
              <div className="space-y-2">
                {GRAVITE.map((g) => {
                  const items = visibles.filter((v) => v.severity === g);
                  return items.length ? (
                    <details key={g} open={g === "critical"} className="group rounded-box border border-base-300 overflow-hidden">
                      <summary className="flex cursor-pointer items-center gap-2 bg-base-200/50 px-3 py-2 text-sm font-medium"><span className={`size-2.5 rounded-full ${TON[g].point}`} />{items.length} {GRAVITE_LABEL[g]}{items.length > 1 ? "s" : ""}</summary>
                      <ul className="divide-y divide-base-300">
                        {items.slice(0, 50).map((v) => (
                          <li key={v.id + v.package} className={`border-l-4 ${TON[g].bord} px-3 py-2 space-y-0.5`}>
                            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                              {v.url ? <a className="link font-mono text-sm font-medium" href={v.url} target="_blank" rel="noreferrer">{v.id}</a> : <span className="font-mono text-sm font-medium">{v.id}</span>}
                              <span className="text-sm">{v.package} <span className="font-mono text-xs text-base-content/60">{v.installed_version}</span></span>
                              <span className="ml-auto">{v.fixed_version ? <span className="badge badge-success badge-outline badge-sm font-mono">corrigé en {v.fixed_version}</span> : <span className="badge badge-ghost badge-sm">pas de correctif</span>}</span>
                            </div>
                            {v.title && <div className="text-xs text-base-content/65 line-clamp-2">{v.title}</div>}
                          </li>
                        ))}
                        {items.length > 50 && <li className="px-3 py-2 text-xs text-base-content/60">… et {items.length - 50} autres</li>}
                      </ul>
                    </details>
                  ) : null;
                })}
              </div>
            </>
          )}
          {report.fallback_reason && <p className="text-[11px] italic text-base-content/45" title={report.fallback_reason}>Analyse faite sur l'image (SBOM non utilisé : {report.fallback_reason.replace(/^SBOM non utilisé : /, "")})</p>}
        </>
      )}
    </div>
  );
}

export default function DockerImageDetail() {
  const params = useParams();
  const id = (params["*"] ?? "").split("/").map(decodeURIComponent).join("/");
  const detail = useAsync<Detail>(() => api.dockerImageDetail(id), [id], (v) => (v && [v.entry.versions.state, v.entry.scan_current.report.state].some((s) => s === "running" || s === "pending") ? 5000 : null));
  const d = detail.data;
  useFilAriane(d ? `${d.entry.stack} · ${d.entry.service}` : id);
  const e = d?.entry;
  const selection = e?.versions.result?.selection;
  const vulns = e?.scan_current.report.result?.vulnerabilities ?? [];
  const graves = vulns.filter((v) => v.severity === "critical" || v.severity === "high").length;
  return (
    <div className="space-y-4">
      {detail.error && <div role="alert" className="alert alert-error text-sm"><AlertTriangle size={16} />{detail.error.message}</div>}
      {detail.loading && !d && <span className="loading loading-spinner loading-lg" />}
      {d && e && (
        <>
          <PageHero
            testId="entete-image"
            visuel={<div className="grid place-items-center size-16 shrink-0 rounded-2xl bg-base-100 shadow-sm border border-base-300"><ImageLogo image={e} size={44} /></div>}
            titre={e.service}
            sousTitre={<>{e.stack}{d.resource.server && <> · serveur {d.resource.server}</>}<br /><code className="text-xs break-all">{e.reference}</code></>}
            actions={<><Avertissements aligne="droite" messages={e.warnings.map((w) => w.message)} /><StatutImage status={e.status} /><button className="btn btn-sm btn-outline gap-1" onClick={() => void detail.reload()}><RefreshCw size={14} /> Relire</button></>}
          />

          <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4" data-testid="tuiles-image">
            <Tuile titre="Version" pied={`Règle ${POLITIQUE[e.update_policy]}`}>
              <div className="flex flex-wrap items-center gap-1.5">
                <span className={`${tag} badge-ghost`}>{e.effective_tag ?? "—"}</span>
                {selection?.suggested && <><ArrowRight size={14} className="text-base-content/40" /><span className={`${tag} badge-info badge-outline`}>{selection.suggested.tag}</span></>}
              </div>
            </Tuile>
            <Tuile titre="Âge minimal" pied={SOURCE_AGE[e.min_age_source]}><span className="text-lg font-semibold">{ageFr(e.min_age_seconds)}</span></Tuile>
            <Tuile titre="Vulnérabilités" pied={<EtatBadge state={e.scan_current.report.state} />}>
              {e.scan_current.report.result
                ? <span className={`text-lg font-semibold inline-flex items-center gap-1.5 ${graves ? "text-error" : vulns.length ? "text-warning" : "text-success"}`}>{graves || vulns.length ? <ShieldAlert size={18} /> : <ShieldCheck size={18} />}{vulns.length}{graves > 0 && <span className="text-xs font-normal">dont {graves} grave{graves > 1 ? "s" : ""}</span>}</span>
                : <span className="text-base-content/60">non analysée</span>}
            </Tuile>
            <Tuile titre="Dernière recherche" pied={<EtatBadge state={e.versions.state} />}><span className="text-sm font-medium">{dateFr(e.versions.computed_at)}</span></Tuile>
          </div>

          <div className="grid gap-4 xl:grid-cols-3">
            <div className="xl:col-span-2 space-y-4 min-w-0">
              <Bloc titre="Vulnérabilités" icon={ShieldCheck}>
                {!e.scan_current.enabled && <div className="text-sm text-base-content/60">Analyse désactivée pour cette image.</div>}
                <Analyse slot={e.scan_current} titre="Référence actuelle" />
                {e.scan_suggested && <><div className="divider my-1" /><Analyse slot={e.scan_suggested} titre="Version suggérée" /></>}
              </Bloc>

              <Bloc titre="Historique Git" icon={History}>
                <p className="text-xs text-base-content/60">{d.history_notice}</p>
                {d.history.limits.length > 0 && <div className="flex items-center gap-1 text-xs text-warning"><Avertissements messages={d.history.limits} titre="Limite de l'historique" testId="limite-historique" />Historique partiel</div>}
                {d.history.entries.length ? (
                  <ol className="space-y-3 border-l-2 border-base-300 pl-5 ml-1">
                    {d.history.entries.map((h) => (
                      <li key={h.commit} className="text-sm relative">
                        <GitCommitHorizontal size={16} className="absolute -left-[1.7rem] top-0.5 bg-base-100 text-primary" />
                        <div className="flex flex-wrap items-center gap-1.5 font-mono text-xs"><span className="badge badge-ghost h-auto whitespace-normal break-all">{h.before ?? "∅"}</span><ArrowRight size={12} className="text-base-content/40" /><span className="badge badge-ghost h-auto whitespace-normal break-all">{h.after ?? "∅"}</span></div>
                        <div className="mt-0.5">{h.subject}</div>
                        <div className="text-xs text-base-content/60"><span className="font-mono">{h.commit}</span> · {dateFr(h.date)} · {h.author}</div>
                      </li>
                    ))}
                  </ol>
                ) : <div className="text-sm text-base-content/60">Aucun changement de référence connu.</div>}
              </Bloc>
            </div>

            <div className="space-y-4 min-w-0">
              <Bloc titre="Versions" icon={Tag}>
                {selection?.more_precise && <div className="text-sm">Version plus précise de la série <span className={`${tag} badge-ghost`}>{selection.more_precise.tag}</span></div>}
                {e.versions.error && <div className="text-xs text-error">{e.versions.error.message}</div>}
                {e.resolution && <div className="text-xs">Variable <code>{e.resolution.variable}</code> → {e.resolution.tag ?? "non résolue"}{e.resolution.source && <> ({e.resolution.source.kind === "deployer" ? `application ${e.resolution.source.application}` : `Coolify ${e.resolution.source.resource}`})</>}</div>}
                {!selection?.more_precise && !e.versions.error && !e.resolution && <div className="text-sm text-base-content/60">Rien de particulier.</div>}
              </Bloc>

              <Bloc titre="Ressource" icon={FolderGit2}>
                <div className="text-sm">Stack <b>{d.resource.stack}</b>{d.resource.server && <> sur <b>{d.resource.server}</b></>}</div>
                <div className="text-sm break-all">Fichier <code className="text-xs">{d.resource.file}</code></div>
                {d.resource.coolify ? <div className="text-sm">Coolify : {d.resource.coolify.coolify} · {d.resource.coolify.name} ({d.resource.coolify.kind})</div> : <div className="text-sm text-base-content/60">Aucun lien Coolify dans le catalogue.</div>}
              </Bloc>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
