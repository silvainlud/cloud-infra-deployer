// Diagnostic : « Mes droits » : uniquement les informations de la personne connectée (modèle, échéance, droits, périmètres, entrées de menu
// avec la permission manquante, stacks accessibles). Source : GET /api/me/droits ; jamais de jeton.
import { AlertTriangle, Check, Clock, Eye, Globe2, KeyRound, Lock, Zap } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../api";
import type { MesDroits } from "../types";

const NOMS: Record<string, string> = {
  applications: "Applications", pipelines: "Pipelines", executions: "Exécutions", sauvegardes: "Sauvegardes", traefik: "Traefik", crons: "Crons",
  diagramme: "Diagramme", keycloak: "Keycloak", clusters: "Clusters", "liens-coolify": "Liens Coolify", "images-docker": "Images Docker",
  confirmations: "Confirmations", acces: "Accès",
};

function duree(s: number) {
  if (s < 90) return `${s} s`;
  if (s < 5400) return `${Math.round(s / 60)} min`;
  return `${Math.floor(s / 3600)} h ${String(Math.round((s % 3600) / 60)).padStart(2, "0")} min`;
}

export default function MesDroitsCarte() {
  const [d, setD] = useState<MesDroits>();
  const [erreur, setErreur] = useState<string>();
  const [reste, setReste] = useState<number | null>(null);
  useEffect(() => { api.mesDroits().then((x) => { setD(x); setReste(x.expire_dans_s); }).catch((e: Error) => setErreur(e.message)); }, []);
  useEffect(() => {
    if (reste === null) return;
    const t = setInterval(() => setReste((r) => (r === null ? r : Math.max(0, r - 1))), 1000);
    return () => clearInterval(t);
  }, [reste === null]);
  if (erreur) return <div role="alert" className="alert alert-warning text-sm" data-testid="mes-droits-erreur">Droits illisibles : {erreur}</div>;
  if (!d) return <div className="flex items-center gap-2 text-sm text-base-content/60"><span className="loading loading-spinner loading-sm" />Lecture de vos droits…</div>;
  const periph = d.modele === "perimetres";
  return (
    <section className="card bg-base-100 border border-base-300" data-testid="carte-mes-droits">
      <div className="card-body gap-4">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="card-title text-base"><KeyRound size={16} /> Mes droits</h2>
          <span className="badge badge-outline">{d.identite.nom}</span>
          <span className={`badge ${periph ? "badge-primary" : "badge-ghost"}`}>{periph ? "Droits par périmètre" : "Rôle historique"}</span>
          {d.niveau && <span className="badge badge-secondary badge-soft" data-testid="niveau" title={`Niveau le plus élevé détenu : ${d.niveau.niveau_max}`}>{d.niveau.libelle}</span>}
          {!periph && <span className="badge badge-ghost">{d.role_historique ?? "aucun rôle"}</span>}
        </div>

        {d.aucun_droit && (
          <div role="alert" className="alert alert-warning text-sm items-start" data-testid="mes-droits-aucun">
            <AlertTriangle size={18} aria-hidden className="shrink-0 mt-0.5" />
            <div><div className="font-medium">Aucun droit</div>
              <div className="text-xs opacity-80">Contactez un administrateur : demandez à être ajouté dans Keycloak à un groupe <code>Deployer | …</code> (par exemple <code>Deployer | Viewer</code>, ou <code>Deployer | &lt;périmètre&gt; - Viewer</code> pour une stack précise).</div></div>
          </div>
        )}
        {d.problemes.length > 0 && (
          <div role="alert" className="alert alert-warning text-sm items-start" data-testid="mes-droits-problemes">
            <AlertTriangle size={18} aria-hidden className="shrink-0 mt-0.5" />
            <div><div className="font-medium">Groupes ignorés ou invalides</div>
              <ul className="text-xs opacity-80 list-disc ml-4">{d.problemes.map((p, i) => <li key={i}>{p}</li>)}</ul>
              <div className="text-xs opacity-80 mt-1">Un groupe <code>Deployer | …</code> sans périmètre valide ne donne aucun droit : voir un administrateur.</div></div>
          </div>
        )}

        {periph && d.valide_jusqu_a && reste !== null && (
          <div className="flex flex-wrap items-center gap-3 rounded-box bg-base-200 p-3 text-sm" data-testid="mes-droits-echeance">
            <Clock size={16} aria-hidden />
            <span>Droits issus de votre jeton, valables jusqu'à <strong>{new Date(d.valide_jusqu_a).toLocaleTimeString("fr-FR")}</strong> (encore {duree(reste)}).</span>
            <span className="text-xs text-base-content/60">{d.renouvelable ? "Renouvelés à l'échéance via un nouveau jeton émis par Keycloak." : "Pas de jeton de renouvellement : reconnexion requise à l'échéance."}</span>
          </div>
        )}
        {d.connexion_depuis_s !== null && <p className="text-xs text-base-content/60">Connexion il y a {duree(d.connexion_depuis_s)} (les actions sensibles exigent une connexion récente).</p>}

        <div>
          <h3 className="text-sm font-semibold mb-2">Entrées du menu</h3>
          <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
            {d.sections.map((s) => (
              <div key={s.id} className={`rounded-box border p-3 text-sm ${s.visible ? "border-success/40 bg-success/5" : "border-base-300 opacity-80"}`} data-testid={`mes-droits-${s.id}`}>
                <div className="flex items-center justify-between gap-2">
                  <span className="font-medium">{NOMS[s.id] ?? s.id}</span>
                  <span className="flex gap-1">
                    <span className={`badge badge-sm gap-1 ${s.visible ? "badge-success" : "badge-ghost"}`}>{s.visible ? <Eye size={11} /> : <Lock size={11} />}{s.visible ? "visible" : "masqué"}</span>
                    {s.visible && <span className={`badge badge-sm gap-1 ${s.agir ? "badge-info" : "badge-ghost"}`}><Zap size={11} />{s.agir ? "action" : "lecture"}</span>}
                  </span>
                </div>
                {!s.visible && s.droit_manquant && <div className="text-xs mt-1">Droit manquant : <code>{s.droit_manquant}</code></div>}
                {s.visible && !s.agir && s.droit_action_manquant && <div className="text-xs mt-1 text-base-content/60">Pour agir : <code>{s.droit_action_manquant}</code></div>}
                {s.visible && s.etendue && <div className="text-xs mt-1 text-base-content/70">{s.etendue === "tous" ? "Tous les périmètres" : s.etendue.join(", ") || "—"}</div>}
              </div>
            ))}
          </div>
        </div>

        {periph && d.droits.globaux && d.droits.globaux.length > 0 && (
          <div><h3 className="text-sm font-semibold mb-2 flex items-center gap-1"><Globe2 size={14} /> Droits globaux</h3>
            <div className="flex flex-wrap gap-1.5">{d.droits.globaux.map((g) => <code key={g} className="badge badge-outline">{g}</code>)}</div></div>
        )}

        {d.stacks && (
          <div data-testid="mes-droits-stacks">
            <h3 className="text-sm font-semibold mb-2">Stacks accessibles {d.stacks.tous ? "(tous les périmètres)" : `(${d.stacks.stacks.length})`}</h3>
            {d.stacks.stacks.length === 0 ? <p className="text-sm text-base-content/60">Aucune stack accessible.</p> : (
              <div className="flex flex-wrap gap-1.5">{d.stacks.stacks.map((s) => <span key={s.stack} className="badge badge-lg badge-outline gap-1" title={s.serveurs.join(", ")}><Check size={12} />{s.stack}<span className="text-xs opacity-60">{s.serveurs.join(" · ")}</span></span>)}</div>
            )}
            {d.stacks.perimetres_sans_stack.length > 0 && <p className="text-xs mt-2 text-warning">Vos groupes visent des périmètres sans stack connue : {d.stacks.perimetres_sans_stack.join(", ")}.</p>}
          </div>
        )}
      </div>
    </section>
  );
}

/** Diagnostic, réservé à `access.manage` : objets sans stack principale résolue (ce qui bloque des opérations ou rend des objets invisibles). */
export function NonResolusCarte() {
  const [d, setD] = useState<Awaited<ReturnType<typeof api.objetsNonResolus>>>();
  const [erreur, setErreur] = useState<string>();
  useEffect(() => { api.objetsNonResolus().then(setD).catch((e: Error) => setErreur(e.message)); }, []);
  return (
    <section className="card bg-base-100 border border-base-300" data-testid="carte-non-resolus">
      <div className="card-body gap-3">
        <h2 className="card-title text-base"><AlertTriangle size={16} /> Objets non rattachés à une stack</h2>
        <p className="text-sm text-base-content/70">Ces objets ne se résolvent vers aucune stack principale : ils sont invisibles des périmètres et les opérations qui les touchent sont refusées (impact indéterminé). Corrigez les liaisons <code>.coolify.yaml</code>, les ressources de <code>keycloak.yaml</code> ou les dossiers du dépôt.</p>
        {erreur && <div role="alert" className="alert alert-warning text-sm">{erreur}</div>}
        {!d && !erreur && <span className="loading loading-spinner loading-sm" />}
        {d && d.total === 0 && <p className="text-sm text-success flex items-center gap-1"><Check size={14} /> Tout se résout.</p>}
        {d && d.total > 0 && (
          <div className="grid gap-2 sm:grid-cols-2" data-testid="non-resolus-liste">
            {d.objets.map((o, i) => (
              <div key={i} className="rounded-box border border-warning/40 bg-warning/5 p-3 text-sm">
                <div className="flex items-center gap-2"><span className="badge badge-sm badge-outline">{o.type}</span><code className="break-all">{o.reference}</code></div>
                <div className="text-xs mt-1">{o.motif}</div>
                {(o.uuid || o.serveur || o.ressource) && <div className="text-xs text-base-content/60 mt-0.5">{[o.serveur, o.uuid, o.ressource].filter(Boolean).join(" · ")}</div>}
              </div>
            ))}
          </div>
        )}
      </div>
    </section>
  );
}
