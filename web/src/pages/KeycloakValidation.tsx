// Assistant « Valider le brouillon » des liens Keycloak (pleine page, étape dans l'URL ?etape=liens|diffs|verifs|pr) :
// 1 Liens (cartes par ressource, retrait possible) › 2 Modifications (diff par fichier) › 3 Vérifications › 4 Pull request (création puis résultat).
// Ne parle que du brouillon des liens Keycloak : rien n'est écrit dans Keycloak ; seule la pull request modifie cloud-infra.
import { ArrowLeft, ArrowRight, Check, CircleAlert, Copy, CircleCheck, CircleX, ExternalLink, FileCode, GitPullRequest, KeyRound, ListChecks, Loader2, ShieldCheck, TriangleAlert, Undo2 } from "lucide-react";
import { useEffect, useState } from "react";
import { ApiError } from "../api";
import DiffView from "../components/DiffView";
import StackIcon from "../components/StackIcon";
import type { ConformiteTracking, ProposedPr } from "../types";

export const ETAPES_KC = ["liens", "diffs", "verifs", "pr"] as const;
export type EtapeKc = 0 | 1 | 2 | 3;
export const etapeKcDepuisUrl = (v: string | null): EtapeKc => { const i = ETAPES_KC.indexOf(v as (typeof ETAPES_KC)[number]); return (i < 0 ? 0 : i) as EtapeKc; };
const LIBELLES = [["Liens", ListChecks], ["Modifications", FileCode], ["Vérifications", ShieldCheck], ["Pull request", GitPullRequest]] as const;

interface Fichier { fichier: string; liens: string[]; par: string; le: string }
interface Verif { id: string; niveau: "ok" | "warn" | "error"; titre: string; texte: string }

const ressourceDe = (f: string) => f.replace(/^src\//, "").replace(/\/keycloak\.yaml$/, "");
function lignes(diff: string) { const l = diff.split("\n"); return { plus: l.filter((x) => x.startsWith("+") && !x.startsWith("+++")).length, moins: l.filter((x) => x.startsWith("-") && !x.startsWith("---")).length }; }

interface EntreeYaml { id: string; realm: string; client_id: string; profil?: string; sections: { cle: string; texte: string }[] }
/** Entrées ajoutées par un diff (lignes « + »), découpées en sections (clé de premier niveau) : lecture sans diff brut. */
function entreesAjoutees(diff: string): EntreeYaml[] {
  const ajoutees = diff.split("\n").filter((l) => l.startsWith("+") && !l.startsWith("+++")).map((l) => l.slice(1));
  const entrees: string[][] = [];
  for (const l of ajoutees) { if (/^  - id:/.test(l)) entrees.push([l.replace(/^  - /, "    ")]); else if (entrees.length) entrees[entrees.length - 1].push(l); }
  return entrees.map((lignes) => {
    const blocs: { cle: string; lignes: string[] }[] = [];
    for (const l of lignes) { const m = l.match(/^    ([A-Za-z_]+):\s*(.*)$/); if (m) blocs.push({ cle: m[1], lignes: [l] }); else if (blocs.length) blocs[blocs.length - 1].lignes.push(l); }
    const val = (c: string) => (blocs.find((b) => b.cle === c)?.lignes[0].replace(/^    [A-Za-z_]+:\s*/, "").replace(/^['"]|['"]$/g, "")) ?? "";
    return { id: val("id"), realm: val("realm"), client_id: val("client_id"), profil: val("profil") || undefined,
      sections: blocs.filter((b) => !["id", "realm", "client_id", "mode"].includes(b.cle)).map((b) => ({ cle: b.cle, texte: b.lignes.map((x) => x.slice(4)).join("\n") })) };
  });
}

const SECTIONS: Record<string, string> = { nom: "Nom", profil: "Profil", urls: "URL et redirections", roles: "Rôles du client", mappers: "Mappers", representation: "Configuration complète (representation)" };

function CarteEntree({ e }: { e: EntreeYaml }) {
  return (
    <div className="rounded-box bg-base-200/40 ring-1 ring-base-300/60 p-3 space-y-2" data-testid="entree-ajoutee">
      <div className="flex flex-wrap items-center gap-2">
        <KeyRound size={14} className="text-primary" aria-hidden /><span className="font-semibold text-sm">{e.client_id}</span>
        <span className="badge badge-ghost badge-sm">{e.realm}</span>
        {e.profil && <span className="badge badge-soft badge-info badge-sm">{e.profil}</span>}
        <span className="badge badge-ghost badge-sm">observe</span>
      </div>
      {e.sections.length === 0 && <p className="text-xs text-base-content/60">Identité seule (la configuration complète n'a pas pu être lue).</p>}
      {e.sections.map((x) => (
        <details key={x.cle} className="rounded-box border border-base-300 bg-base-100">
          <summary className="cursor-pointer px-3 py-1.5 text-xs font-medium">{SECTIONS[x.cle] ?? x.cle}</summary>
          <pre className="px-3 pb-2 text-xs font-mono overflow-x-auto text-base-content/80">{x.texte}</pre>
        </details>
      ))}
    </div>
  );
}

function verifier(d: ConformiteTracking, peut: boolean): Verif[] {
  const v: Verif[] = [];
  const obs = d.sources.filter((s) => s.erreur);
  const ok = (id: string, titre: string, texte: string): Verif => ({ id, niveau: "ok", titre, texte });
  v.push(peut ? ok("role", "Droit opérateur", "Vous pouvez proposer la pull request.") : { id: "role", niveau: "error", titre: "Droit opérateur", texte: "Le droit opérateur Keycloak est requis pour proposer la pull request." });
  v.push(d.total > 0 ? ok("vide", "Brouillon non vide", `${d.total} lien${d.total > 1 ? "s" : ""} à proposer.`) : { id: "vide", niveau: "error", titre: "Brouillon non vide", texte: "Le brouillon est vide." });
  v.push(obs.length ? { id: "applicable", niveau: "error", titre: "Fichiers inchangés dans le dépôt", texte: obs.map((s) => s.erreur).join(" ; ") } : ok("applicable", "Fichiers inchangés dans le dépôt", "Le brouillon s'applique au dépôt tel qu'il est maintenant."));
  v.push(ok("yaml", "YAML valide", "Chaque entrée est relue par le validateur du deployer avant d'entrer au brouillon."));
  v.push(ok("systeme", "Aucun client système", "Les clients système, déjà déclarés ou à examiner sont refusés à l'ajout ; aucun doublon d'identifiant."));
  v.push(d.publication.disponible ? ok("publication", "Jeton GitHub et publication", `Publication possible vers ${d.publication.depot} (base ${d.publication.base}).`) : { id: "publication", niveau: "error", titre: "Jeton GitHub et publication", texte: d.publication.raison ?? "Publication impossible." });
  v.push(ok("branche", "Branche autorisée", "La branche est créée sous liens-keycloak/ ; aucune autre branche n'est touchée."));
  if (d.blocage && !v.some((x) => x.niveau === "error")) v.push({ id: "blocage", niveau: "error", titre: "Blocage", texte: d.blocage });
  if (d.apercu.length > 3) v.push({ id: "fichiers", niveau: "warn", titre: "Portée", texte: `${d.apercu.length} fichiers keycloak.yaml modifiés : relisez bien les diffs.` });
  return v;
}

export default function KeycloakValidation({ suivi: d, fichiers, peut, retirer, creer, apresCreation, etape, onEtape, onFermer }: {
  suivi: ConformiteTracking; fichiers: Fichier[]; peut: boolean; retirer: (fichier: string) => Promise<unknown>; creer: () => Promise<ProposedPr>;
  apresCreation: () => Promise<unknown>; etape: EtapeKc; onEtape: (e: EtapeKc, remplacer?: boolean) => void; onFermer: () => void;
}) {
  const [pr, setPr] = useState<ProposedPr>();
  const [creation, setCreation] = useState(false);
  const [err, setErr] = useState<string>();
  const [busy, setBusy] = useState<string>();
  const [brut, setBrut] = useState<Set<string>>(new Set());
  const [copie, setCopie] = useState<string>();
  const basculer = (f: string, b: boolean) => setBrut((x) => { const n = new Set(x); if (b) n.add(f); else n.delete(f); return n; });
  const copier = (cle: string, t: string) => void navigator.clipboard?.writeText(t).then(() => { setCopie(cle); setTimeout(() => setCopie(undefined), 1500); });
  const verifs = verifier(d, peut);
  const bloque = verifs.some((v) => v.niveau === "error");
  const nb = d.total;
  const accessible = (i: number) => i <= 2 || (i === 3 && (!!pr || (!bloque && nb > 0)));
  useEffect(() => { if (!accessible(etape)) onEtape((bloque ? 2 : 0) as EtapeKc, true); }, [etape, bloque, nb, pr]); // eslint-disable-line react-hooks/exhaustive-deps
  const lancer = async () => {
    setCreation(true); setErr(undefined);
    try { setPr(await creer()); await apresCreation(); } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setCreation(false); }
  };
  const retire = async (f: string) => { setBusy(f); try { await retirer(f); } catch (e) { setErr(e instanceof Error ? e.message : String(e)); } finally { setBusy(undefined); } };
  const suivant = etape < 3 && !((etape === 0 && nb === 0) || (etape === 2 && bloque));

  return (
    <section className="max-w-3xl mx-auto space-y-5" aria-label="Validation du brouillon Keycloak" data-testid="validation-keycloak">
      <button type="button" className="btn btn-ghost btn-sm gap-1.5" onClick={onFermer} data-testid="wizard-fermer"><ArrowLeft size={14} />Retour à Keycloak</button>
      <header className="keycloak-hero space-y-1">
        <h1 className="text-2xl font-bold tracking-tight flex items-center gap-2"><span className="grid place-items-center size-10 rounded-xl bg-primary/15 text-primary"><GitPullRequest size={20} /></span>Valider les liens Keycloak</h1>
        <p className="text-sm text-base-content/70">Les liens du brouillon deviennent une pull request sur cloud-infra. Rien n'est écrit dans Keycloak.</p>
      </header>
      <ol className="steps w-full text-xs" aria-label="Étapes" data-testid="wizard-etapes">
        {LIBELLES.map(([l, Icone], i) => (
          <li key={l} className={`step ${i <= etape || (i === 3 && !!pr) ? "step-primary" : ""}`} aria-current={i === etape ? "step" : undefined} data-etape={i + 1}>
            <button type="button" className="inline-flex items-center gap-1 disabled:opacity-60" disabled={!accessible(i) || (!!pr && i < 3)} onClick={() => onEtape(i as EtapeKc)}><Icone size={12} />{l}</button>
          </li>
        ))}
      </ol>
      {err && <div role="alert" className="alert alert-error text-sm" data-testid="wizard-erreur"><CircleX size={16} /><span className="flex-1">{err}</span>{etape === 3 && !pr && <button className="btn btn-sm" onClick={() => void lancer()} disabled={creation}>Réessayer</button>}</div>}

      {etape === 0 && (
        <div className="space-y-3" data-testid="etape-recap">
          <div className="flex items-center gap-2"><h2 className="font-semibold">Liens à proposer</h2><span className="badge badge-ghost">{nb}</span></div>
          {fichiers.length === 0 ? <p className="alert text-sm"><CircleAlert size={16} />Le brouillon est vide.</p> : (
            <ul className="space-y-3">
              {fichiers.map((f) => {
                const res = ressourceDe(f.fichier);
                return (
                  <li key={f.fichier} className="rounded-box border border-base-300 bg-base-100 p-3 space-y-2" data-testid="recap-element" data-id={f.fichier}>
                    <div className="flex items-center gap-3">
                      <div className="grid place-items-center size-10 rounded-xl bg-base-200 ring-1 ring-base-300 shrink-0" aria-hidden><StackIcon stack={res} server={res.split("/")[0]} size={20} /></div>
                      <div className="min-w-0 flex-1"><div className="font-semibold leading-tight truncate">{res.split("/").slice(1).join("/") || res}</div><div className="font-mono text-xs text-base-content/60 truncate">{f.fichier}</div></div>
                      <button className="btn btn-ghost btn-sm gap-1" disabled={!peut || busy === f.fichier} onClick={() => void retire(f.fichier)} data-testid="recap-retirer" aria-label={`Retirer les liens de ${res} du brouillon`}><Undo2 size={14} />Retirer</button>
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="badge badge-soft badge-primary gap-1">{f.liens.length} client{f.liens.length > 1 ? "s" : ""} ajouté{f.liens.length > 1 ? "s" : ""}</span>
                      <div role="group" aria-label="Présentation" className="join ml-auto">
                        <button type="button" className={`btn btn-xs join-item ${!brut.has(f.fichier) ? "btn-primary" : ""}`} aria-pressed={!brut.has(f.fichier)} onClick={() => basculer(f.fichier, false)}>Lisible</button>
                        <button type="button" className={`btn btn-xs join-item ${brut.has(f.fichier) ? "btn-primary" : ""}`} aria-pressed={brut.has(f.fichier)} onClick={() => basculer(f.fichier, true)} data-testid="diff-brut">Diff brut</button>
                      </div>
                    </div>
                    {brut.has(f.fichier)
                      ? <DiffView diff={d.apercu.find((a) => a.fichier === f.fichier)?.diff ?? ""} testId="diff-global" />
                      : <div className="space-y-2">{entreesAjoutees(d.apercu.find((a) => a.fichier === f.fichier)?.diff ?? "").map((e, i) => <CarteEntree key={i} e={e} />)}</div>}
                    <p className="text-xs text-base-content/60">Lien en mode <code>observe</code> : le client est reconnu, rien n'est modifié dans Keycloak.</p>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      )}

      {etape === 1 && (
        <div className="space-y-3" data-testid="etape-diffs">
          <h2 className="font-semibold">Modifications du dépôt</h2>
          {d.apercu.length === 0 && <p className="alert text-sm">Aucun fichier modifié.</p>}
          {d.apercu.map((f, i) => {
            const n = lignes(f.diff);
            return (
              <details key={f.fichier} open={i === 0} className="rounded-box border border-base-300 bg-base-100" data-testid="diff-fichier">
                <summary className="cursor-pointer px-3 py-2 flex items-center gap-2 text-sm"><FileCode size={15} className="text-primary shrink-0" /><span className="font-mono truncate flex-1">{f.fichier}</span><span className="text-success text-xs">+{n.plus}</span>{n.moins > 0 && <span className="text-error text-xs">−{n.moins}</span>}</summary>
                <div className="px-3 pb-3"><DiffView diff={f.diff} testId="diff-global" /></div>
              </details>
            );
          })}
        </div>
      )}

      {etape === 2 && (
        <div className="space-y-3" data-testid="etape-verifs">
          <h2 className="font-semibold">Vérifications</h2>
          <ul className="grid gap-2 sm:grid-cols-2">
            {verifs.map((v) => {
              const ton = { ok: "border-success/40", warn: "border-warning/50", error: "border-error/50" }[v.niveau];
              return (
                <li key={v.id} className={`rounded-box border ${ton} bg-base-100 p-3 flex items-start gap-2.5`} data-testid="verif" data-niveau={v.niveau}>
                  {v.niveau === "ok" ? <CircleCheck size={18} className="text-success shrink-0 mt-0.5" /> : v.niveau === "warn" ? <TriangleAlert size={18} className="text-ambre shrink-0 mt-0.5" /> : <CircleX size={18} className="text-error shrink-0 mt-0.5" />}
                  <div className="min-w-0"><div className="text-sm font-medium">{v.titre}</div><p className="text-xs text-base-content/70">{v.texte}</p></div>
                </li>
              );
            })}
          </ul>
          {bloque && <div role="alert" className="alerte-ambre text-sm" data-testid="verifs-bloquantes"><TriangleAlert size={16} />Une vérification bloque la création : corrigez-la avant de continuer.</div>}
        </div>
      )}

      {etape === 3 && !pr && (
        <div className="space-y-3" data-testid="etape-creation">
          <h2 className="font-semibold">Créer la pull request</h2>
          <div className="rounded-box border border-base-300 bg-base-100 p-4 space-y-2 text-sm">
            <div className="flex items-center gap-2"><GitPullRequest size={16} className="text-primary" /><strong data-testid="pr-titre">Liens Keycloak : {nb} changement{nb > 1 ? "s" : ""}</strong></div>
            <div className="text-base-content/70">Dépôt <span className="font-mono">{d.publication.depot}</span> · base <span className="font-mono">{d.publication.base}</span></div>
            <div className="rounded-box bg-base-200/50 p-3 space-y-1"><p className="text-xs font-medium">Description (aperçu)</p>
              <ul className="list-disc pl-5 text-xs text-base-content/70">{fichiers.map((f) => <li key={f.fichier}><span className="font-mono">{f.fichier}</span> : {f.liens.join(", ")} (mode observe)</li>)}</ul></div>
            <p className="text-xs text-base-content/50">Le titre, la branche (liens-keycloak/…) et la description sont écrits par le serveur ; seul ce brouillon y figure. Ils ne sont pas modifiables ici.</p>
          </div>
          {creation && <div role="status" aria-busy="true" data-testid="creation-en-cours" className="space-y-2"><p className="text-sm flex items-center gap-2"><Loader2 size={16} className="animate-spin" />Création de la pull request en cours (branche, commit, ouverture)…</p><div className="skeleton h-4 w-2/3" /><div className="skeleton h-4 w-1/2" /></div>}
        </div>
      )}

      {etape === 3 && pr && (
        <div className="rounded-box border border-success/40 bg-base-100 p-6 text-center space-y-3" role="status" data-testid="etape-resultat">
          <div className="mx-auto grid place-items-center size-16 rounded-full bg-success/15 text-success keycloak-entree"><CircleCheck size={34} /></div>
          <h2 className="text-lg font-semibold" data-testid="pr-creee">Pull request créée : #{pr.numero}</h2>
          <p className="text-sm text-base-content/70">Branche <span className="font-mono">{pr.branche}</span>. Les liens existeront une fois la pull request fusionnée.</p>
          <div className="flex flex-wrap justify-center gap-2">
            <a className="btn btn-primary btn-sm" href={pr.url} target="_blank" rel="noreferrer" data-testid="ouvrir-pr-wizard"><ExternalLink size={14} />Ouvrir la PR</a>
            <button className="btn btn-soft btn-sm" onClick={() => copier("branche", pr.branche)}><Copy size={14} />{copie === "branche" ? "Copié" : "Copier la branche"}</button>
            <button className="btn btn-soft btn-sm" onClick={() => copier("url", pr.url)}><Copy size={14} />{copie === "url" ? "Copié" : "Copier le lien"}</button>
          </div>
        </div>
      )}

      <footer className="flex items-center justify-between gap-2">
        <button className="btn btn-ghost" disabled={etape === 0 || creation || !!pr} onClick={() => onEtape((etape - 1) as EtapeKc)} data-testid="wizard-precedent"><ArrowLeft size={15} />Précédent</button>
        {etape < 3 && <button className="btn btn-primary" disabled={!suivant} onClick={() => onEtape((etape + 1) as EtapeKc)} data-testid="wizard-suivant">Suivant<ArrowRight size={15} /></button>}
        {etape === 3 && !pr && <button className="btn btn-primary" disabled={creation || bloque} onClick={() => void lancer()} data-testid="proposer-pr">{creation ? <Loader2 size={15} className="animate-spin" /> : <GitPullRequest size={15} />}{err ? "Réessayer" : "Créer la pull request"}</button>}
        {pr && <button className="btn" onClick={onFermer} data-testid="wizard-terminer"><Check size={15} />Terminer</button>}
      </footer>
    </section>
  );
}
