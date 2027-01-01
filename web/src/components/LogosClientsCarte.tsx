import { ImageUp, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError } from "../api";
import { fmtDate } from "../format";
import { logosApi, type EtatLogo, type LigneLogo, type LogosClients } from "../logosApi";

const ETAT: Record<EtatLogo, { libelle: string; ton: string; accent: string }> = {
  a_jour: { libelle: "À jour", ton: "ok", accent: "ui-ok" },
  sans_image: { libelle: "Sans image", ton: "neutre", accent: "ui-neutre" },
  erreur: { libelle: "En erreur", ton: "bad", accent: "ui-erreur" },
};

function intervalle(s: number | null): string {
  if (s == null) return "coupée";
  if (s % 86400 === 0) return `${s / 86400} j`;
  if (s % 3600 === 0) return `${s / 3600} h`;
  return `${Math.round(s / 60)} min`;
}

function Ligne({ l, version }: { l: LigneLogo; version: string }) {
  const e = ETAT[l.etat];
  return (
    <li className={`card bg-base-100 border border-base-300 ui-carte ui-statique ${e.accent}`} data-testid={`logo-${l.realm}-${l.client_id}`}>
      <div className="card-body flex-row items-start gap-4 p-4">
        <div className="size-16 shrink-0 grid place-items-center rounded-lg bg-base-200 border border-base-300 overflow-hidden" aria-hidden={!l.apercu}>
          {l.apercu
            ? <img src={`${logosApi.apercu(l.realm, l.client_id)}&v=${encodeURIComponent(version)}`} alt={`Logo publié de ${l.client_id}`} width={64} height={64} className="object-contain" loading="lazy" />
            : <ImageUp size={22} className="text-base-content/40" />}
        </div>
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-semibold break-all">{l.client_id}</span>
            <span className="ui-pastille" data-ton="neutre">{l.realm}</span>
            <span className="ui-pastille" data-ton={e.ton}>{e.libelle}</span>
          </div>
          <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-sm">
            <dt className="text-base-content/60">Source</dt><dd className="break-all">{l.source ?? "aucune image"}</dd>
            <dt className="text-base-content/60">Dimensions</dt><dd>{l.largeur && l.hauteur ? `${l.largeur} × ${l.hauteur} px` : "—"}</dd>
            <dt className="text-base-content/60">Dernier envoi</dt><dd>{l.envoye_le ? fmtDate(l.envoye_le) : "jamais"}</dd>
            <dt className="text-base-content/60">Objet</dt><dd className="break-all font-mono text-xs">{l.cle}</dd>
          </dl>
          {l.erreur && <p role="alert" className="text-sm text-error break-words">{l.erreur}</p>}
        </div>
      </div>
    </li>
  );
}

/** Carte « Logos des clients » : état de la publication S3, passage forcé et liste des clients synchronisés. */
export default function LogosClientsCarte() {
  const [d, setD] = useState<LogosClients | null>(null);
  const [erreur, setErreur] = useState<string | null>(null);
  const [masque, setMasque] = useState(false);
  const [envoi, setEnvoi] = useState(false);
  const actif = useRef(true);

  const lire = useCallback(async () => {
    try { const r = await logosApi.lire(); if (actif.current) { setD(r); setErreur(null); } return r; }
    catch (e: unknown) {
      if (!actif.current) return null;
      if (e instanceof ApiError && (e.status === 403 || e.status === 401)) setMasque(true); // réservé aux administrateurs
      else setErreur(e instanceof Error ? e.message : "Impossible de lire l'état des logos.");
      return null;
    }
  }, []);

  useEffect(() => { actif.current = true; void lire(); return () => { actif.current = false; }; }, [lire]);
  // tant qu'un passage est en cours, l'état est relu
  const enCours = d?.etat.en_cours ?? false;
  useEffect(() => {
    if (!enCours) return;
    const t = setInterval(() => void lire(), 2000);
    return () => clearInterval(t);
  }, [enCours, lire]);

  async function forcer() {
    setEnvoi(true); setErreur(null);
    try { await logosApi.rafraichir(); await lire(); }
    catch (e: unknown) { setErreur(e instanceof Error ? e.message : "Impossible de lancer le rafraîchissement."); }
    finally { setEnvoi(false); }
  }

  if (masque) return null;
  const etat = d?.etat;
  const version = etat?.dernier_passage ?? "0";
  return (
    <section className="card bg-base-100 border border-base-300" data-testid="carte-logos-clients">
      <div className="card-body gap-3">
        <h2 className="card-title text-base"><ImageUp size={16} /> Logos des clients</h2>
        <p className="text-sm">Logos des clients Keycloak convertis en PNG et publiés dans un bucket S3, où les thèmes Keycloak les affichent.</p>
        {erreur && <div role="alert" className="alert alert-error text-sm">{erreur}</div>}
        {!d && !erreur && <p className="text-sm text-base-content/60">Lecture de l'état…</p>}
        {etat && (
          <>
            <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm" data-testid="logos-etat">
              <dt className="text-base-content/60">État</dt>
              <dd>{etat.actif
                ? <span className="ui-pastille" data-ton="ok">Activée</span>
                : <span className="ui-pastille" data-ton="warn">Désactivée</span>}</dd>
              {!etat.actif && <>
                <dt className="text-base-content/60">Variables manquantes</dt>
                <dd className="font-mono text-xs break-all">{etat.manquantes.join(", ")}</dd>
              </>}
              {etat.reglage && <>
                <dt className="text-base-content/60">Bucket</dt><dd className="break-all">{etat.reglage.bucket} <span className="text-base-content/60">({etat.reglage.hote})</span></dd>
                <dt className="text-base-content/60">Fréquence</dt><dd>{intervalle(etat.reglage.intervalle_secondes)}</dd>
              </>}
              {etat.actif && <>
                <dt className="text-base-content/60">Dernier passage</dt>
                <dd>{etat.en_cours ? "en cours…" : etat.dernier_passage ? fmtDate(etat.dernier_passage) : "aucun depuis le démarrage"}</dd>
                <dt className="text-base-content/60">Prochain passage</dt>
                <dd>{etat.prochain_passage ? fmtDate(etat.prochain_passage) : etat.reglage?.intervalle_secondes == null ? "tâche périodique coupée" : "—"}</dd>
              </>}
              {etat.dernier_resume && <>
                <dt className="text-base-content/60">Résultat</dt>
                <dd>{etat.dernier_resume.clients} clients : {etat.dernier_resume.envoyes} envoyés, {etat.dernier_resume.inchanges} inchangés, {etat.dernier_resume.sans_image} sans image, {etat.dernier_resume.supprimes} supprimés, {etat.dernier_resume.erreurs} en erreur{etat.dernier_resume.force ? " (passage forcé)" : ""}</dd>
              </>}
            </dl>
            {etat.derniere_erreur && <p role="alert" className="text-sm text-error break-words">{etat.derniere_erreur}</p>}
            <div>
              <button type="button" className="btn btn-sm btn-outline" onClick={forcer} disabled={envoi || !etat.actif || etat.en_cours}>
                <RefreshCw size={14} className={etat.en_cours ? "animate-spin" : ""} />{etat.en_cours ? "Passage en cours…" : "Forcer le rafraîchissement"}
              </button>
            </div>
            {etat.actif && d.clients.length === 0 && !etat.en_cours && <p className="text-sm text-base-content/60">Aucun client synchronisé pour l'instant.</p>}
            {d.clients.length > 0 && <ul className="space-y-2" aria-label="Clients synchronisés">{d.clients.map((l) => <Ligne key={`${l.realm}/${l.client_id}`} l={l} version={version} />)}</ul>}
          </>
        )}
      </div>
    </section>
  );
}
