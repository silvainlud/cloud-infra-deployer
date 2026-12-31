// Panneau latéral (droite) : détails d'une route Traefik, ouvert au clic sur sa carte. Données déjà chargées par la page (aucune API de plus).
// Accessible : role="dialog" aria-modal, Échap / clic sur l'overlay / bouton ferment, focus piégé puis rendu à l'élément d'origine.
import { ExternalLink, FileText, Globe, KeyRound, Layers, Lock, Network, Puzzle, Server, TriangleAlert, X } from "lucide-react";
import { useEffect, useId, useRef, type ReactNode } from "react";
import StackIcon from "../../components/StackIcon";
import { accentRoute, type Accent, type Route_ } from "./route";

const BANDE: Record<Accent, string> = { "ui-ok": "border-t-success", "ui-info": "border-t-info", "ui-examiner": "border-t-warning", "ui-neutre": "border-t-base-300" };
const ETAT: Record<Accent, string> = { "ui-ok": "Accès restreint", "ui-info": "Public", "ui-examiner": "À examiner", "ui-neutre": "Sans domaine" };
const TON: Record<Accent, string> = { "ui-ok": "ok", "ui-info": "info", "ui-examiner": "warn", "ui-neutre": "neutre" };

function Ligne({ k, children, testId }: { k: string; children: ReactNode; testId?: string }) {
  return <div className="grid grid-cols-[7.5rem_1fr] gap-x-3 gap-y-0.5 py-2" data-testid={testId}><dt className="text-xs text-base-content/70 pt-0.5">{k}</dt><dd className="text-sm min-w-0 break-words">{children}</dd></div>;
}

export default function DrawerRoute({ route: r, serveur, onClose }: { route: Route_; serveur: string; onClose: () => void }) {
  const box = useRef<HTMLElement>(null);
  const closeBtn = useRef<HTMLButtonElement>(null);
  const titreId = useId();
  const accent = accentRoute(r);
  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    closeBtn.current?.focus();
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") { e.preventDefault(); onClose(); return; }
      if (e.key !== "Tab" || !box.current) return;
      const f = [...box.current.querySelectorAll<HTMLElement>("a[href], button:not([disabled])")];
      if (f.length === 0) return;
      const first = f[0], last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
      else if (!box.current.contains(document.activeElement)) { e.preventDefault(); first.focus(); }
    };
    document.addEventListener("keydown", key);
    return () => { document.removeEventListener("keydown", key); prev?.focus?.(); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const titre = r.domaine ? r.domaine.replace(/^https?:\/\//, "") : r.stack;
  return (
    <div className="fixed inset-0 z-50" data-testid="route-drawer">
      <div className="drawer-fade absolute inset-0 bg-black/45" onClick={onClose} aria-hidden data-testid="route-drawer-overlay" />
      <aside ref={box} role="dialog" aria-modal="true" aria-labelledby={titreId}
        className={`drawer-in absolute inset-y-0 right-0 w-[28rem] max-w-full bg-base-100 border-l border-base-300 border-t-4 ${BANDE[accent]} shadow-2xl overflow-y-auto overscroll-contain`}>
        <div className="p-4 border-b border-base-300 flex items-start gap-3">
          <span className="grid place-items-center size-11 rounded-xl bg-base-200 shrink-0"><StackIcon stack={r.stack} service={r.service ?? undefined} server={serveur} size={26} /></span>
          <div className="min-w-0 flex-1 space-y-1">
            <span className="ui-pastille" data-ton={TON[accent]}>{ETAT[accent]}</span>
            <h2 id={titreId} className="font-semibold text-lg leading-tight break-all">{titre}</h2>
            <p className="text-xs text-base-content/70 font-mono">{serveur} / {r.stack}</p>
          </div>
          <button ref={closeBtn} className="btn btn-ghost btn-sm btn-square" onClick={onClose} aria-label="Fermer le détail" data-testid="route-drawer-fermer"><X size={16} /></button>
        </div>
        <dl className="px-4 py-2 divide-y divide-base-300">
          <Ligne k="Domaine" testId="drawer-domaine">
            {r.domaine
              ? <a className="link link-primary inline-flex items-center gap-1 break-all" href={r.domaine} target="_blank" rel="noreferrer noopener">{r.domaine}<ExternalLink size={12} aria-hidden /></a>
              : r.etat === "aucun_domaine" ? "Aucun domaine configuré dans Coolify"
              : <span className="inline-flex items-center gap-1"><TriangleAlert size={13} aria-hidden />Domaines non vérifiables{r.acces_cause ? <> : {r.acces_cause}</> : null}</span>}
          </Ligne>
          <Ligne k="Stack"><span className="font-mono">{r.stack}</span></Ligne>
          <Ligne k="Serveur"><span className="inline-flex items-center gap-1"><Server size={13} aria-hidden />{serveur}</span></Ligne>
          <Ligne k="Service">{r.service ? <span className="font-mono">{r.service}</span> : <span className="text-base-content/70">non identifié par Coolify</span>}</Ligne>
          <Ligne k="Routeur">{r.routeur ? <span className="font-mono">{r.routeur}</span> : <span className="text-base-content/70">généré par Coolify ou non identifié</span>}</Ligne>
          <Ligne k="Port interne">{r.port ?? <span className="text-base-content/70">non renseigné</span>}</Ligne>
          <Ligne k="Accès" testId="drawer-acces">
            {r.acces === "inconnu"
              ? <span className="inline-flex flex-wrap items-center gap-1.5"><span className="ui-pastille" data-ton="warn"><TriangleAlert size={12} aria-hidden />Inconnu</span><span className="text-xs text-base-content/70">{r.acces_cause ?? "non vérifiable"}</span></span>
              : r.reseau === "restreint_vpn"
              ? <span className="inline-flex flex-wrap items-center gap-1.5"><span className="ui-pastille" data-ton="ok"><Lock size={12} aria-hidden />VPN requis</span><span className="text-xs text-base-content/70">réservé au réseau Headscale (middleware private-app)</span></span>
              : <span className="inline-flex flex-wrap items-center gap-1.5"><span className="ui-pastille" data-ton="warn"><Globe size={12} aria-hidden />Public</span><span className="text-xs text-base-content/70">aucun middleware d'accès sur la route déclarée</span></span>}
          </Ligne>
          <Ligne k="Authentification">
            {r.acces === "inconnu" ? <span className="text-base-content/70">non vérifiable</span>
              : r.auth === "oidc_forward_auth"
              ? <span className="inline-flex flex-wrap items-center gap-1.5"><span className="ui-pastille" data-ton="primary"><KeyRound size={12} aria-hidden />OIDC</span><span className="text-xs text-base-content/70">forwardAuth (oauth2-proxy, Keycloak)</span></span>
              : <span className="text-base-content/70">aucune au niveau Traefik</span>}
          </Ligne>
          <Ligne k="DNS Headscale">
            {r.dns_headscale === true ? <span className="ui-pastille" data-ton="info"><Network size={12} aria-hidden />présent</span>
              : r.dns_headscale === false ? <span className="inline-flex flex-wrap items-center gap-1.5"><span className="ui-pastille" data-ton="warn"><TriangleAlert size={12} aria-hidden />manquant</span><span className="text-xs text-base-content/70">à ajouter dans <code>commun/headscale/ips-tailnet.yaml</code>, puis <code>make dns</code></span></span>
              : <span className="text-base-content/70">sans objet</span>}
          </Ligne>
          <Ligne k="Middlewares" testId="drawer-middlewares">
            {r.middlewares.length === 0 && r.middlewares_inconnus.length === 0 ? <span className="text-base-content/70">aucun</span> : (
              <span className="flex flex-wrap gap-1.5">
                {r.middlewares.map((m) => <span key={m} className="ui-pastille" data-ton="neutre"><Layers size={12} aria-hidden />{m}</span>)}
                {r.middlewares_inconnus.map((m) => <span key={`i-${m}`} className="ui-pastille" data-ton="warn" title="Middleware non reconnu : affiché tel quel, sans effet sur l'accès"><Puzzle size={12} aria-hidden />{m} · non reconnu</span>)}
              </span>
            )}
          </Ligne>
          <Ligne k="Source">
            <span className="block">Domaine : Coolify{r.equipe ? <> (équipe <code>{r.equipe}</code>{r.ressource ? <>, ressource <code>{r.ressource}</code></> : null})</> : null}</span>
            <span className="inline-flex items-center gap-1 break-all"><FileText size={13} aria-hidden />Accès : {r.fichier ? <code>{r.fichier}</code> : "aucun compose consulté"}</span>
          </Ligne>
        </dl>
        <p className="px-4 pb-4 text-xs text-base-content/70">L'accès est la configuration <strong>déclarée</strong> par le compose du dépôt, pas une preuve du routage déployé. Points d'entrée et TLS sont décrits par les fichiers dynamiques (onglet « Fichiers dynamiques »).</p>
      </aside>
    </div>
  );
}
