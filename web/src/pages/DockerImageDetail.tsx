import { AlertTriangle, ArrowRight, FolderGit2, GitCommitHorizontal, History, RefreshCw, ShieldAlert, ShieldCheck, Tag } from "lucide-react";
import { useParams } from "react-router-dom";
import { api } from "../api";
import { useFilAriane } from "../components/FilAriane";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { DockerImageDetail as Detail, ScanSlot } from "../types";
import { ageFr, dateFr, EtatBadge, GRAVITE, GRAVITE_LABEL, ImageLogo, POLITIQUE, SOURCE_AGE, StatutImage } from "./dockerImagesShared";

function Bloc({ titre, icon: Icon, children, testId }: { titre: string; icon: typeof Tag; children: React.ReactNode; testId?: string }) {
  return (
    <section className="rounded-box border border-base-300 bg-base-100 overflow-hidden" data-testid={testId}>
      <h2 className="flex items-center gap-2 px-4 py-2.5 bg-base-200/50 border-b border-base-300 font-semibold"><Icon size={16} className="text-base-content/60" />{titre}</h2>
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

function Analyse({ slot, titre }: { slot: ScanSlot; titre: string }) {
  const report = slot.report.result;
  return (
    <div className="space-y-1.5" data-testid="analyse">
      <div className="flex flex-wrap items-center gap-2"><span className="font-medium text-sm">{titre}</span><code className="text-xs">{slot.reference}</code><EtatBadge state={slot.report.state} /></div>
      {!slot.enabled && <div className="text-xs text-base-content/60">Analyse désactivée pour cette image.</div>}
      {slot.unavailable_reason && <div className="text-xs text-base-content/60">{slot.unavailable_reason}</div>}
      {slot.image && <div className="text-xs text-base-content/60 font-mono break-all">{slot.image.platform} · {slot.image.digest}</div>}
      {slot.identification.error && <div className="text-xs text-error">Identification : {slot.identification.error.message}</div>}
      {slot.report.error && <div className="text-xs text-error">Analyse : {slot.report.error.message}</div>}
      {report && (
        <>
          <div className="text-xs text-base-content/60">Méthode {report.method === "sbom" ? "SBOM" : "image"} · {dateFr(report.scanned_at)}{report.db_version && ` · base Trivy ${report.db_version}`}</div>
          {report.fallback_reason && <div className="text-xs text-warning">Repli sur l'image : {report.fallback_reason}</div>}
          {report.warnings.map((w) => <div key={w} className="text-xs text-warning">{w}</div>)}
          {report.vulnerabilities.length === 0
            ? <div className="text-xs text-success inline-flex items-center gap-1"><ShieldCheck size={13} /> Aucune vulnérabilité connue</div>
            : GRAVITE.map((g) => {
              const items = report.vulnerabilities.filter((v) => v.severity === g);
              return items.length ? (
                <details key={g} open={g === "critical" || g === "high"} className="rounded border border-base-300 px-2 py-1">
                  <summary className="cursor-pointer text-sm">{items.length} {GRAVITE_LABEL[g]}{items.length > 1 ? "s" : ""}</summary>
                  <ul className="mt-1 space-y-0.5">
                    {items.slice(0, 50).map((v) => (
                      <li key={v.id + v.package} className="text-xs"><span className="font-mono">{v.url ? <a className="link" href={v.url} target="_blank" rel="noreferrer">{v.id}</a> : v.id}</span> · {v.package} {v.installed_version}{v.fixed_version ? ` → corrigé en ${v.fixed_version}` : " (pas de correctif)"}</li>
                    ))}
                    {items.length > 50 && <li className="text-xs text-base-content/60">… et {items.length - 50} autres</li>}
                  </ul>
                </details>
              ) : null;
            })}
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
            actions={<><StatutImage status={e.status} /><button className="btn btn-sm btn-outline gap-1" onClick={() => void detail.reload()}><RefreshCw size={14} /> Relire</button></>}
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
                {d.history.limits.map((l) => <div key={l} className="alert alert-warning py-1 px-3 text-xs" data-testid="limite-historique">{l}</div>)}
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
                {e.warnings.map((w) => <div key={w.code + w.message} className="text-xs text-warning">{w.message}</div>)}
                {!selection?.more_precise && !e.versions.error && !e.resolution && !e.warnings.length && <div className="text-sm text-base-content/60">Rien de particulier.</div>}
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
