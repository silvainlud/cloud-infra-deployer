// Assistant « Resynchroniser depuis Keycloak » (pleine page, pas de modale) : 1 Écarts › 2 Aperçu du YAML › 3 Brouillon › Résultat.
// Sens inverse du plan : le keycloak.yaml d'un client DÉJÀ lié est rapproché de la configuration réelle lue dans Keycloak. Rien n'est écrit
// dans Keycloak ; seul le bloc du client dans le keycloak.yaml est régénéré, au brouillon puis par la pull request des liens.
// Le détail avant/après d'un écart s'ouvre en place (bouton « i »), jamais dans une fenêtre.
import KeycloakEtapes from "./KeycloakEtapes";
import { ArrowLeft, ArrowRight, CircleAlert, CircleCheck, CircleX, ClipboardCheck, FileCode, FileDiff, GitCompareArrows, Info, KeyRound, Lock, Minus, Pencil, Plus, RefreshCw, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { ApiError } from "../api";
import ErreurBrouillon, { erreurDeBrouillon } from "./KeycloakBrouillonErreur";
import { keycloakApi, type EcartFichier, type ResyncEcarts, type ResyncPrepare } from "../keycloakApi";

const ETAPES = [{ label: "Écarts", icone: GitCompareArrows }, { label: "Aperçu du YAML", icone: FileDiff }, { label: "Brouillon", icone: ClipboardCheck }] as const;

export interface CibleResync { realm: string; client_id: string }
const clef = (c: CibleResync) => `${c.realm}/${c.client_id}`;
const idEcart = (c: CibleResync, e: EcartFichier) => `${clef(c)}§${e.cle}`;

const SECTIONS: Record<string, string> = {
  nom: "Nom", profil: "Profil", "urls.racine": "URL racine", "urls.redirections": "Redirections", "urls.deconnexion": "Déconnexion", "urls.origines": "Origines web", "urls.hotes_supplementaires": "Hôtes supplémentaires",
  "roles.client": "Rôles du client", mappers: "Mappers", "representation.attributes": "Attributs", representation: "Configuration avancée",
};
const titreSection = (s: string) => SECTIONS[s] ?? (s.startsWith("representation.") ? `Configuration · ${s.slice("representation.".length)}` : s);
const GENRES = {
  ajoute: { libelle: "à ajouter au fichier", aide: "présent dans Keycloak, absent du fichier", Icone: Plus, classe: "badge-success" },
  modifie: { libelle: "à mettre à jour", aide: "valeur différente dans Keycloak", Icone: Pencil, classe: "badge-info" },
  retire: { libelle: "à retirer du fichier", aide: "absent de Keycloak", Icone: Minus, classe: "badge-warning" },
} as const;

const court = (t: string | null, n = 70) => (t == null ? "" : (t.replace(/\s+/g, " ").trim().length > n ? `${t.replace(/\s+/g, " ").trim().slice(0, n)}…` : t.replace(/\s+/g, " ").trim()) || "(vide)");

function LigneDiff({ l }: { l: string }) {
  return <div className={l.startsWith("+") && !l.startsWith("+++") ? "text-success" : l.startsWith("-") && !l.startsWith("---") ? "text-error" : "text-base-content/70"}>{l || " "}</div>;
}

function EcartLigne({ e, coche, onBascule }: { e: EcartFichier; coche: boolean; onBascule: () => void }) {
  const [detail, setDetail] = useState(false);
  const g = GENRES[e.genre];
  return (
    <li className="rounded-box" data-testid="ligne-ecart" data-genre={e.genre}>
      <div className="flex items-start gap-2 px-2 py-1.5 hover:bg-base-200/60 rounded-box">
        <label className="flex items-start gap-2 min-w-0 flex-1 cursor-pointer">
          <input type="checkbox" className="checkbox checkbox-sm checkbox-primary mt-0.5" checked={coche && !e.au_brouillon} disabled={e.au_brouillon} onChange={onBascule} aria-label={`${g.libelle} : ${titreSection(e.section)} ${e.element}`} data-testid={`coche-ecart-${e.cle}`} />
          <span className="min-w-0 flex-1 space-y-0.5">
            <span className="flex flex-wrap items-center gap-1.5">
              <span className={`badge badge-sm badge-soft gap-1 ${g.classe}`}><g.Icone size={11} />{g.libelle}</span>
              <span className="text-sm font-medium">{titreSection(e.section)}</span>
              {e.element && <code className="font-mono text-xs break-all">{court(e.element, 60)}</code>}
              {e.au_brouillon && <span className="badge badge-sm badge-ghost gap-1" data-testid="deja-au-brouillon" title="Le brouillon en cours de ce fichier le couvre déjà"><ClipboardCheck size={10} />déjà au brouillon</span>}
              {e.documentaire && <span className="badge badge-sm badge-ghost gap-1" title="Rôle d'un client intégré : documentaire, jamais synchronisé"><Lock size={10} />documentaire</span>}
            </span>
            {e.genre === "modifie" && <span className="block text-xs text-base-content/70 font-mono break-all"><span className="text-error">{court(e.avant)}</span> → <span className="text-success">{court(e.apres)}</span></span>}
          </span>
        </label>
        <button type="button" className="btn btn-ghost btn-xs btn-square" aria-label="Détail de l'écart" aria-expanded={detail} onClick={() => setDetail(!detail)} data-testid="detail-ecart"><Info size={14} /></button>
      </div>
      {detail && (
        <div className="ml-8 mb-2 grid gap-2 sm:grid-cols-2 text-xs" data-testid="detail-ecart-contenu">
          <div><p className="text-base-content/60 mb-1">Dans le fichier</p><pre className="rounded-box bg-base-200 p-2 overflow-x-auto whitespace-pre-wrap break-all">{e.avant ?? "(absent)"}</pre></div>
          <div><p className="text-base-content/60 mb-1">Dans Keycloak</p><pre className="rounded-box bg-base-200 p-2 overflow-x-auto whitespace-pre-wrap break-all">{e.apres ?? "(absent)"}</pre></div>
          <p className="sm:col-span-2 text-base-content/60">{g.aide}.{e.documentaire ? " Les rôles d'un client intégré restent documentaires : ils ne sont jamais synchronisés vers Keycloak." : ""}</p>
        </div>
      )}
    </li>
  );
}

type Chargement = { etat: "charge" } | { etat: "ok"; d: ResyncEcarts } | { etat: "erreur"; message: string };

export default function KeycloakResync({ cibles, titre, peut, onFermer, onAjoute }: { cibles: CibleResync[]; titre: string; peut: boolean; onFermer: () => void; onAjoute: (message?: string) => void }) {
  const [etape, setEtape] = useState(0);
  const [lu, setLu] = useState<Record<string, Chargement>>({});
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [apercus, setApercus] = useState<Record<string, { chargement?: boolean; p?: ResyncPrepare; erreur?: string }>>({});
  const [envoi, setEnvoi] = useState(false);
  const [erreur, setErreur] = useState<string>();
  const [codeErreur, setCodeErreur] = useState<string>();
  const [faits, setFaits] = useState<ResyncPrepare[]>([]);
  const [terminee, setTerminee] = useState(false);

  const lire = async () => {
    setLu(Object.fromEntries(cibles.map((c) => [clef(c), { etat: "charge" } as Chargement])));
    const choisis = new Set<string>();
    for (const c of cibles) {
      try {
        const d = await keycloakApi.resyncEcarts(c.realm, c.client_id);
        setLu((x) => ({ ...x, [clef(c)]: { etat: "ok", d } }));
        d.ecarts.filter((e) => !e.documentaire && !e.au_brouillon).forEach((e) => choisis.add(idEcart(c, e)));
        setSel((x) => new Set([...x, ...d.ecarts.filter((e) => !e.documentaire && !e.au_brouillon).map((e) => idEcart(c, e))]));
      } catch (e) {
        setLu((x) => ({ ...x, [clef(c)]: { etat: "erreur", message: e instanceof ApiError ? e.message : (e as Error).message } }));
      }
    }
  };
  useEffect(() => { void lire(); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const parClient = useMemo(() => cibles.map((c) => {
    const l = lu[clef(c)];
    const ecarts = l?.etat === "ok" ? l.d.ecarts : [];
    return { c, l, ecarts, choisis: ecarts.filter((e) => !e.au_brouillon && sel.has(idEcart(c, e))) };
  }), [cibles, lu, sel]);
  const total = parClient.reduce((n, x) => n + x.choisis.length, 0);
  const enCours = parClient.some((x) => x.l?.etat === "charge" || !x.l);
  const avecEcarts = parClient.filter((x) => x.choisis.length > 0);
  const bascule = (id: string) => setSel((x) => { const n = new Set(x); if (n.has(id)) n.delete(id); else n.add(id); return n; });
  const tout = (c: CibleResync, ecarts: EcartFichier[], v: boolean) => setSel((x) => { const n = new Set(x); ecarts.filter((e) => !e.au_brouillon).forEach((e) => (v ? n.add(idEcart(c, e)) : n.delete(idEcart(c, e)))); return n; });

  // Étape 2 : diff du fichier avec les écarts choisis (lecture, rien au brouillon).
  useEffect(() => {
    if (etape !== 1) return;
    let vivant = true;
    (async () => {
      for (const x of avecEcarts) {
        const k = clef(x.c);
        setApercus((a) => ({ ...a, [k]: { chargement: true } }));
        try { const p = await keycloakApi.resyncApercu(x.c.realm, x.c.client_id, x.choisis.map((e) => e.cle)); if (vivant) setApercus((a) => ({ ...a, [k]: { p } })); }
        catch (e) { if (vivant) setApercus((a) => ({ ...a, [k]: { erreur: (e as Error).message } })); }
      }
    })();
    return () => { vivant = false; };
  }, [etape]); // eslint-disable-line react-hooks/exhaustive-deps
  const apercuPret = avecEcarts.length > 0 && avecEcarts.every((x) => apercus[clef(x.c)]?.p);
  const apercuErreur = avecEcarts.some((x) => apercus[clef(x.c)]?.erreur);

  const valider = async () => {
    setEnvoi(true); setErreur(undefined);
    const ok: ResyncPrepare[] = [...faits];
    try {
      for (const x of avecEcarts) {
        if (ok.some((f) => f.realm === x.c.realm && f.client_id === x.c.client_id)) continue;
        ok.push(await keycloakApi.resyncBrouillon(x.c.realm, x.c.client_id, x.choisis.map((e) => e.cle)));
        setFaits([...ok]);
      }
      setTerminee(true); onAjoute(`Resynchronisation de ${avecEcarts.length} client(s) ajoutée au brouillon (${total} écart(s)).`);
    } catch (e) { setErreur(e instanceof ApiError ? e.message : (e as Error).message); setCodeErreur(e instanceof ApiError ? e.code : undefined); onAjoute(); }
    finally { setEnvoi(false); }
  };

  const geres = parClient.filter((x) => x.l?.etat === "ok" && !x.l.d.observe && x.choisis.length > 0);
  return (
    <section className="space-y-5" aria-labelledby="titre-resync" data-testid="assistant-resync">
      <header className="flex flex-wrap items-center gap-3">
        <button className="btn btn-ghost btn-sm gap-1" onClick={onFermer} data-testid="resync-retour"><ArrowLeft size={15} /> Clients</button>
        <h1 id="titre-resync" className="text-xl font-semibold flex items-center gap-2"><RefreshCw size={20} className="text-primary" /> Resynchroniser depuis Keycloak</h1>
        <span className="text-sm text-base-content/60">{titre}</span>
      </header>
      {!terminee && (
        <nav aria-label="Progression" className="space-y-2">
          <KeycloakEtapes etapes={ETAPES} courante={etape} libelle="Étapes de la resynchronisation" />
          <progress className="progress progress-primary w-full h-1" value={etape + 1} max={ETAPES.length} aria-label={`Étape ${etape + 1} sur ${ETAPES.length}`} />
        </nav>
      )}
      <div className="rounded-box border border-base-300 bg-base-100 p-4 sm:p-6 space-y-4 min-h-72">
        {terminee ? (
          <div className="space-y-4 text-center" role="status" data-testid="resync-resultat">
            <div className="mx-auto grid place-items-center size-14 rounded-full bg-success/15 text-success"><CircleCheck size={30} /></div>
            <h2 className="text-lg font-semibold">Ajouté au brouillon</h2>
            <p className="text-sm text-base-content/70">{faits.map((f) => f.client_id).join(", ")} · {faits.reduce((n, f) => n + f.ecarts.length, 0)} écart(s) dans {[...new Set(faits.map((f) => f.fichier))].join(", ")}</p>
            <p className="text-xs text-base-content/60">Rien n'a été écrit dans Keycloak ni dans le dépôt. Validez le brouillon (barre en bas de page) pour proposer la pull request.</p>
            <div className="flex flex-wrap justify-center gap-2"><Link className="btn btn-primary btn-sm" to="/keycloak/valider" data-testid="resync-valider">Valider le brouillon</Link><button className="btn btn-ghost btn-sm" onClick={onFermer} data-testid="resync-terminer">Retour aux clients</button></div>
          </div>
        ) : etape === 0 ? (
          <div className="space-y-4" data-testid="resync-etape-ecarts">
            <div><h2 className="font-medium">Écarts entre les fichiers et Keycloak</h2><p className="text-sm text-base-content/60">Le fichier de chaque client lié est comparé à sa configuration réelle. Cochez ce que le fichier doit reprendre ; les secrets ne sont jamais lus ni repris.</p></div>
            {parClient.map(({ c, l, ecarts, choisis }) => (
              <article key={clef(c)} className="rounded-box border border-base-300 p-3 space-y-2" data-testid={`resync-client-${c.client_id}`}>
                <header className="flex flex-wrap items-center gap-2">
                  <span className="grid place-items-center size-8 rounded-lg bg-base-200 ring-1 ring-base-300" aria-hidden><KeyRound size={16} /></span>
                  <div className="min-w-0"><h3 className="font-semibold truncate">{c.client_id}</h3><p className="font-mono text-xs text-base-content/60 truncate">{c.realm}{l?.etat === "ok" ? ` · ${l.d.fichier}` : ""}</p></div>
                  {l?.etat === "ok" && <span className={`badge badge-sm badge-soft ${l.d.observe ? "badge-info" : "badge-success"}`}>{l.d.observe ? "lien (observe)" : "géré"}</span>}
                  {l?.etat === "ok" && ecarts.length > 0 && <span className="ml-auto flex items-center gap-1 text-xs"><span className="text-base-content/60">{choisis.length}/{ecarts.length}</span><button type="button" className="btn btn-ghost btn-xs" onClick={() => tout(c, ecarts, true)}>Tout</button><button type="button" className="btn btn-ghost btn-xs" onClick={() => tout(c, ecarts, false)}>Aucun</button></span>}
                </header>
                {(!l || l.etat === "charge") && <p className="text-sm text-base-content/70 flex items-center gap-2"><span className="loading loading-spinner loading-sm" />Lecture complète du client dans Keycloak…</p>}
                {l?.etat === "erreur" && <div role="alert" className="alert alert-error text-sm"><CircleX size={16} />{l.message}</div>}
                {l?.etat === "ok" && (
                  <>
                    {l.d.avertissements.map((a, i) => <p key={i} className="alerte-ambre text-xs items-center"><TriangleAlert size={14} />{a}</p>)}
                    {ecarts.length === 0
                      ? <p className="text-sm text-success flex items-center gap-2" data-testid="aucun-ecart"><CircleCheck size={16} />Aucun écart : le fichier correspond à Keycloak, rien à proposer.</p>
                      : <ul className="space-y-0.5" aria-label={`Écarts de ${c.client_id}`}>{ecarts.map((e) => <EcartLigne key={e.cle} e={e} coche={sel.has(idEcart(c, e))} onBascule={() => bascule(idEcart(c, e))} />)}</ul>}
                  </>
                )}
              </article>
            ))}
          </div>
        ) : etape === 1 ? (
          <div className="space-y-4" data-testid="resync-etape-apercu">
            <div><h2 className="font-medium">Aperçu du fichier resynchronisé</h2><p className="text-sm text-base-content/60">Seul le bloc de chaque client est régénéré ; le reste du fichier est conservé tel quel. Le résultat est relu par le deployer et vérifié contre <code>.yamllint</code>.</p></div>
            {avecEcarts.map((x) => {
              const a = apercus[clef(x.c)];
              return (
                <article key={clef(x.c)} className="rounded-box border border-base-300 p-3 space-y-2">
                  <header className="flex flex-wrap items-center gap-2"><FileCode size={15} className="text-primary" /><span className="font-mono text-sm break-all">{x.l?.etat === "ok" ? x.l.d.fichier : x.c.client_id}</span><span className="text-xs text-base-content/60">{x.c.client_id} · {x.choisis.length} écart(s)</span></header>
                  {(!a || a.chargement) && <p className="text-sm text-base-content/70 flex items-center gap-2"><span className="loading loading-spinner loading-sm" />Calcul du fichier…</p>}
                  {a?.erreur && (erreurDeBrouillon(a.erreur)
                    ? <ErreurBrouillon message={a.erreur} onRetire={() => setEtape(0)} testId="resync-erreur-apercu" />
                    : <div role="alert" className="alert alert-error text-sm" data-testid="resync-erreur-apercu"><CircleX size={16} />{a.erreur}</div>)}
                  {a?.p && (<>
                    {a.p.avertissements.map((w, i) => <p key={i} className="text-xs text-base-content/70 flex items-start gap-1.5"><Info size={13} className="mt-0.5 shrink-0" />{w}</p>)}
                    <pre className="rounded-box bg-base-200 p-3 text-xs overflow-x-auto" data-testid="resync-diff">{a.p.diff.split("\n").map((l, i) => <LigneDiff key={i} l={l} />)}</pre>
                  </>)}
                </article>
              );
            })}
          </div>
        ) : (
          <div className="space-y-4" data-testid="resync-etape-brouillon">
            <h2 className="font-medium">Récapitulatif</h2>
            <p className="text-sm">{total} écart(s) sur {avecEcarts.length} client(s) seront ajoutés au brouillon : {avecEcarts.map((x) => x.c.client_id).join(", ")}.</p>
            <div className="grid gap-3 sm:grid-cols-2 text-sm">
              <div className="rounded-box border border-success/30 bg-success/5 p-3"><p className="font-medium text-success flex items-center gap-1.5"><ClipboardCheck size={14} />Sera fait</p><p>Le bloc de chaque client est mis à jour dans le brouillon du <code>keycloak.yaml</code>, à proposer avec les autres liens en une pull request cloud-infra.</p></div>
              <div className="rounded-box border border-base-300 p-3"><p className="font-medium flex items-center gap-1.5"><Lock size={14} />Ne sera pas fait</p><p>Aucune écriture dans Keycloak, ni dans le dépôt tant que la pull request n'est pas fusionnée.</p></div>
            </div>
            {geres.length > 0 && <p className="alerte-ambre text-sm items-center" data-testid="resync-avert-gere"><TriangleAlert size={16} />{geres.map((x) => x.c.client_id).join(", ")} : client géré, le fichier est la source de vérité. Cette resynchronisation remplace la déclaration par l'état de Keycloak.</p>}
            {!peut && <div role="alert" className="alert alert-error alert-soft text-sm"><CircleAlert size={16} />Le droit opérateur Keycloak est requis.</div>}
            {erreur && (erreurDeBrouillon(erreur, codeErreur)
              ? <ErreurBrouillon message={erreur} onRetire={() => { setErreur(undefined); setCodeErreur(undefined); onAjoute("Brouillon du fichier retiré."); }} testId="resync-erreur" />
              : <div role="alert" className="alert alert-error text-sm" data-testid="resync-erreur"><CircleX size={16} />{erreur}{" "}{faits.length > 0 && <span>({faits.length} déjà au brouillon.)</span>}</div>)}
          </div>
        )}
      </div>
      {!terminee && (
        <footer className="flex items-center justify-between gap-2">
          <button className="btn btn-ghost" onClick={() => (etape === 0 ? onFermer() : setEtape(etape - 1))} disabled={envoi} data-testid="resync-precedent"><ArrowLeft size={15} />{etape === 0 ? "Annuler" : "Précédent"}</button>
          {etape === 0 && <button className="btn btn-primary" onClick={() => setEtape(1)} disabled={enCours || total === 0 || !peut} data-testid="resync-suivant">Aperçu du YAML <ArrowRight size={15} /></button>}
          {etape === 1 && <button className="btn btn-primary" onClick={() => setEtape(2)} disabled={!apercuPret || apercuErreur} data-testid="resync-suivant">Suivant <ArrowRight size={15} /></button>}
          {etape === 2 && <button className="btn btn-primary" onClick={() => void valider()} disabled={envoi || !peut || avecEcarts.length === 0} data-testid="resync-confirmer">{envoi ? <span className="loading loading-spinner loading-sm" /> : <ClipboardCheck size={15} />} Ajouter au brouillon</button>}
        </footer>
      )}
    </section>
  );
}
