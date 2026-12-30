import { AlertTriangle, ArrowLeft, GitCommitHorizontal, History, RefreshCw, ShieldCheck } from "lucide-react";
import { Link, useParams } from "react-router-dom";
import { api } from "../api";
import { useFilAriane } from "../components/FilAriane";
import { useAsync } from "../hooks";
import type { DockerImageDetail as Detail, ScanSlot } from "../types";
import { ageFr, dateFr, EtatBadge, GRAVITE, GRAVITE_LABEL, ImageLogo, POLITIQUE, SOURCE_AGE, StatutImage } from "./dockerImagesShared";

function Bloc({ titre, children }: { titre: string; children: React.ReactNode }) {
  return <section className="rounded-box border border-base-300 bg-base-100 p-4 space-y-2"><h2 className="font-semibold">{titre}</h2>{children}</section>;
}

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
  return (
    <div className="space-y-4">
      <Link to="/images-docker" className="btn btn-ghost btn-sm gap-1 -ml-2"><ArrowLeft size={15} /> Images Docker</Link>
      {detail.error && <div role="alert" className="alert alert-error text-sm"><AlertTriangle size={16} />{detail.error.message}</div>}
      {detail.loading && !d && <span className="loading loading-spinner loading-lg" />}
      {d && e && (
        <>
          <header className="flex flex-wrap items-center gap-4" data-testid="entete-image">
            <ImageLogo image={e} size={56} />
            <div className="min-w-0">
              <h1 className="text-2xl font-bold tracking-tight">{e.service}</h1>
              <div className="text-sm text-base-content/70">{e.stack}{d.resource.server && <> · serveur {d.resource.server}</>}</div>
              <code className="text-xs break-all">{e.reference}</code>
            </div>
            <div className="ml-auto"><StatutImage status={e.status} /></div>
          </header>

          <div className="grid gap-4 lg:grid-cols-2">
            <Bloc titre="Ressource">
              <div className="text-sm">Stack <b>{d.resource.stack}</b>{d.resource.server && <> sur <b>{d.resource.server}</b></>}</div>
              <div className="text-sm">Fichier <code className="text-xs">{d.resource.file}</code></div>
              {d.resource.coolify ? <div className="text-sm">Coolify : {d.resource.coolify.coolify} · {d.resource.coolify.name} ({d.resource.coolify.kind})</div> : <div className="text-sm text-base-content/60">Aucun lien Coolify dans le catalogue.</div>}
            </Bloc>

            <Bloc titre="Versions">
              <div className="flex flex-wrap gap-x-6 gap-y-1 text-sm">
                <span>Tag effectif <b className="font-mono">{e.effective_tag ?? "—"}</b></span>
                <span>Suggestion <b className="font-mono">{selection?.suggested?.tag ?? "—"}</b></span>
                {selection?.more_precise && <span>Plus précise <b className="font-mono">{selection.more_precise.tag}</b></span>}
              </div>
              <div className="text-xs text-base-content/60">Règle {POLITIQUE[e.update_policy]} · âge minimal {ageFr(e.min_age_seconds)} ({SOURCE_AGE[e.min_age_source]})</div>
              <div className="flex items-center gap-2 text-xs">Recherche <EtatBadge state={e.versions.state} /><span className="text-base-content/60">{dateFr(e.versions.computed_at)}</span></div>
              {e.versions.error && <div className="text-xs text-error">{e.versions.error.message}</div>}
              {e.resolution && <div className="text-xs">Variable <code>{e.resolution.variable}</code> → {e.resolution.tag ?? "non résolue"}{e.resolution.source && <> ({e.resolution.source.kind === "deployer" ? `application ${e.resolution.source.application}` : `Coolify ${e.resolution.source.resource}`})</>}</div>}
              {e.warnings.map((w) => <div key={w.code + w.message} className="text-xs text-warning">{w.message}</div>)}
            </Bloc>
          </div>

          <Bloc titre="Vulnérabilités">
            {!e.scan_current.enabled && <div className="text-sm text-base-content/60">Analyse désactivée pour cette image.</div>}
            <Analyse slot={e.scan_current} titre="Référence actuelle" />
            {e.scan_suggested && <Analyse slot={e.scan_suggested} titre="Version suggérée" />}
          </Bloc>

          <Bloc titre="Historique Git">
            <p className="text-xs text-base-content/60 inline-flex items-center gap-1"><History size={13} /> {d.history_notice}</p>
            {d.history.limits.map((l) => <div key={l} className="alert alert-warning py-1 px-3 text-xs" data-testid="limite-historique">{l}</div>)}
            {d.history.entries.length ? (
              <ol className="space-y-2 border-l border-base-300 pl-4">
                {d.history.entries.map((h) => (
                  <li key={h.commit} className="text-sm relative">
                    <GitCommitHorizontal size={14} className="absolute -left-[1.45rem] top-1 bg-base-100 text-base-content/50" />
                    <div className="font-mono text-xs">{h.before ?? "∅"} → {h.after ?? "∅"}</div>
                    <div>{h.subject}</div>
                    <div className="text-xs text-base-content/60"><span className="font-mono">{h.commit}</span> · {dateFr(h.date)} · {h.author}</div>
                  </li>
                ))}
              </ol>
            ) : <div className="text-sm text-base-content/60">Aucun changement de référence connu.</div>}
          </Bloc>
          <button className="btn btn-ghost btn-sm" onClick={() => void detail.reload()}><RefreshCw size={14} /> Relire</button>
        </>
      )}
    </div>
  );
}
