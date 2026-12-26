// Page Keycloak (étapes 1 et 2) : clients de chaque realm couvert, classés en Gérés / Non liés / Système.
// Lecture seule côté Keycloak : « Lire » lance la tâche `keycloak-lecture`, « Lier » la tâche `keycloak-lien` (base du deployer seulement).
// L'onglet Système est en lecture seule absolue : aucun bouton n'y est rendu. Aucun secret n'existe dans les données reçues.
import { KeyRound, Link2, Lock, RefreshCw, ShieldCheck, TriangleAlert } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { api, ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import { keycloakApi, RAISONS_SYSTEME, type InventaireRealm, type LigneClient, type StatutKeycloak } from "../keycloakApi";

type Onglet = "geres" | "non_lies" | "systeme";

const TYPE = (l: LigneClient) => (l.client.bearer_only ? "bearer-only" : l.client.public ? "public" : "confidentiel");

function Etat({ l }: { l: LigneClient }) {
  return <span className={`badge badge-sm ${l.client.actif ? "badge-success badge-soft" : "badge-ghost"}`}>{l.client.actif ? "actif" : "désactivé"}</span>;
}

function DialogueLien({ realm, client, ressources, onDone }: { realm: string; client: string; ressources: string[]; onDone: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [ressource, setRessource] = useState("");
  const [erreur, setErreur] = useState<string>();
  const [envoi, setEnvoi] = useState(false);
  const ouvrir = () => { setRessource(""); setErreur(undefined); dialog.current?.showModal(); };
  const valider = async () => {
    setEnvoi(true); setErreur(undefined);
    try { await keycloakApi.lier(realm, client, ressource.trim()); dialog.current?.close(); onDone(); }
    catch (e) { setErreur(e instanceof ApiError ? e.message : (e as Error).message); }
    finally { setEnvoi(false); }
  };
  return (
    <>
      <button className="btn btn-xs btn-outline" onClick={ouvrir} data-testid={`lier-${client}`}><Link2 size={13} /> Lier</button>
      <dialog ref={dialog} className="modal" data-testid={`dialogue-lien-${client}`}>
        <form method="dialog" className="modal-box" onSubmit={(e) => { e.preventDefault(); if (ressource.trim() && !envoi) void valider(); }}>
          <h3 className="font-semibold text-lg">Lier {client}</h3>
          <p className="text-sm text-base-content/70 mt-1">Associe ce client du realm <code>{realm}</code> à une ressource du catalogue. Rien n'est modifié dans Keycloak : le lien n'existe que dans la base du deployer.</p>
          <label className="form-control mt-4 block">
            <span className="label-text text-sm">Ressource</span>
            {ressources.length > 0
              ? <select className="select select-bordered w-full mt-1 font-mono" value={ressource} onChange={(e) => setRessource(e.target.value)} data-testid="lien-ressource">
                  <option value="">Choisir…</option>{ressources.map((r) => <option key={r} value={r}>{r}</option>)}
                </select>
              : <input className="input input-bordered w-full mt-1 font-mono" value={ressource} onChange={(e) => setRessource(e.target.value)} placeholder="ex. project/bield" data-testid="lien-ressource" />}
          </label>
          {erreur && <div role="alert" className="alert alert-error mt-3 text-sm" data-testid="erreur-lien">{erreur}</div>}
          <div className="modal-action">
            <button type="button" className="btn btn-ghost" onClick={() => dialog.current?.close()}>Annuler</button>
            <button type="submit" className="btn btn-primary" disabled={!ressource.trim() || envoi} data-testid="confirmer-lien">{envoi ? <span className="loading loading-spinner loading-sm" /> : <Link2 size={15} />} Lier</button>
          </div>
        </form>
        <form method="dialog" className="modal-backdrop"><button aria-label="Fermer">fermer</button></form>
      </dialog>
    </>
  );
}

function Table({ children, vide }: { children: React.ReactNode; vide?: string }) {
  return children ? <div className="overflow-x-auto rounded-box border border-base-300 bg-base-100"><table className="table table-sm">{children}</table></div> : <div className="alert text-sm">{vide}</div>;
}

function Geres({ lignes }: { lignes: LigneClient[] }) {
  const geres = lignes.filter((l) => l.classe.classe === "gere");
  const examiner = lignes.filter((l) => l.classe.classe === "a_examiner");
  const par = new Map<string, LigneClient[]>();
  for (const l of geres) par.set(l.ressource ?? "sans ressource", [...(par.get(l.ressource ?? "sans ressource") ?? []), l]);
  return (
    <div className="space-y-4" data-testid="onglet-geres">
      {geres.length === 0 && <div className="alert text-sm" data-testid="geres-vide">Aucun client géré : le deployer n'en gère aucun à ce stade (les clients se déclarent dans un <code>keycloak.yaml</code> de stack).</div>}
      {[...par.entries()].map(([res, ls]) => (
        <section key={res} className="space-y-2">
          <h3 className="text-sm font-medium text-base-content/70 font-mono">{res}</h3>
          <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">{ls.map((l) => (
            <article key={l.client.uuid} className="card bg-base-100 border border-base-300"><div className="card-body p-4 gap-1">
              <div className="font-mono font-semibold truncate">{l.client.client_id}</div>
              <div className="text-xs text-base-content/60">{TYPE(l)} · <Etat l={l} /></div>
            </div></article>
          ))}</div>
        </section>
      ))}
      {examiner.length > 0 && (
        <section className="space-y-2" data-testid="a-examiner">
          <h3 className="text-sm font-medium text-warning flex items-center gap-1"><TriangleAlert size={14} /> À examiner · {examiner.length}</h3>
          <p className="text-xs text-base-content/60">Aucune écriture tant que l'ambiguïté n'est pas résolue (déclarer le client, ou corriger l'attribut dans Keycloak).</p>
          <Table>
            <thead><tr><th>Client</th><th>Raison</th></tr></thead>
            <tbody>{examiner.map((l) => <tr key={l.client.uuid}><td className="font-mono">{l.client.client_id}</td><td>{l.classe.classe === "a_examiner" ? l.classe.raison : ""}</td></tr>)}</tbody>
          </Table>
        </section>
      )}
    </div>
  );
}

function NonLies({ lignes, realm, peutLier, ressources, onLie }: { lignes: LigneClient[]; realm: string; peutLier: boolean; ressources: string[]; onLie: () => void }) {
  const nl = lignes.filter((l) => l.classe.classe === "non_lie");
  return (
    <div data-testid="onglet-non-lies">
      <Table vide="Aucun client non lié dans ce realm.">
        {nl.length > 0 && <>
          <thead><tr><th>Client</th><th>Type</th><th>Redirections</th><th>Ressource liée</th><th /></tr></thead>
          <tbody>{nl.map((l) => (
            <tr key={l.client.uuid} data-testid={`ligne-${l.client.client_id}`}>
              <td><div className="font-mono">{l.client.client_id}</div>{l.client.nom && <div className="text-xs text-base-content/60">{l.client.nom}</div>}</td>
              <td>{TYPE(l)} <Etat l={l} /></td>
              <td className="text-xs max-w-72 truncate" title={l.client.redirections.join("\n")}>{l.client.redirections.length ? `${l.client.redirections.length} · ${l.client.redirections[0]}` : "—"}</td>
              <td className="font-mono text-xs" data-testid="ressource-liee">{l.ressource ?? "—"}</td>
              <td className="text-right">{peutLier
                ? <DialogueLien realm={realm} client={l.client.client_id} ressources={ressources} onDone={onLie} />
                : <span className="tooltip tooltip-left" data-tip="Droit opérateur Keycloak requis"><button className="btn btn-xs btn-outline" disabled><Link2 size={13} /> Lier</button></span>}</td>
            </tr>
          ))}</tbody>
        </>}
      </Table>
    </div>
  );
}

/** Lecture seule absolue : ni bouton, ni lien d'action, ni formulaire dans cet onglet. */
function Systeme({ lignes }: { lignes: LigneClient[] }) {
  const sys = lignes.filter((l) => l.classe.classe === "systeme");
  return (
    <div data-testid="onglet-systeme">
      <p className="text-xs text-base-content/60 mb-2 flex items-center gap-1"><Lock size={12} /> Lecture seule : ces clients ne sont jamais modifiés par le deployer.</p>
      <Table vide="Aucun client système lu.">
        {sys.length > 0 && <>
          <thead><tr><th>Client</th><th>Type</th><th>Raison de la protection</th></tr></thead>
          <tbody>{sys.map((l) => (
            <tr key={l.client.uuid} data-testid={`systeme-${l.client.client_id}`}>
              <td className="font-mono">{l.client.client_id}</td><td>{TYPE(l)}</td>
              <td>{l.classe.classe === "systeme" ? (RAISONS_SYSTEME[l.classe.raison] ?? l.classe.raison) : ""}</td>
            </tr>
          ))}</tbody>
        </>}
      </Table>
    </div>
  );
}

function Realm({ r, peutLier, ressources, onLie }: { r: InventaireRealm; peutLier: boolean; ressources: string[]; onLie: () => void }) {
  const [onglet, setOnglet] = useState<Onglet>("non_lies");
  const n = (c: string) => r.clients.filter((l) => l.classe.classe === c).length;
  const onglets: [Onglet, string, number][] = [["geres", "Gérés", n("gere") + n("a_examiner")], ["non_lies", "Non liés", n("non_lie")], ["systeme", "Système", n("systeme")]];
  return (
    <section className="space-y-3" data-testid={`realm-${r.realm}`}>
      <header className="flex flex-wrap items-center gap-2">
        <h2 className="text-lg font-semibold flex items-center gap-2"><KeyRound size={16} className="text-base-content/60" />{r.realm}</h2>
        <span className="badge badge-sm badge-success badge-soft">couvert</span>
        <span className="text-xs text-base-content/60">{r.clients.length} client(s)</span>
      </header>
      {r.erreur ? <div role="alert" className="alert alert-error text-sm" data-testid="realm-erreur"><TriangleAlert size={16} />{r.erreur}</div> : (
        <>
          <div role="tablist" className="tabs tabs-box w-fit">
            {onglets.map(([id, label, count]) => (
              <button key={id} role="tab" className={`tab ${onglet === id ? "tab-active" : ""}`} onClick={() => setOnglet(id)} data-testid={`onglet-${id}`}>{label} <span className="ml-1 text-base-content/50">{count}</span></button>
            ))}
          </div>
          {onglet === "geres" && <Geres lignes={r.clients} />}
          {onglet === "non_lies" && <NonLies lignes={r.clients} realm={r.realm} peutLier={peutLier} ressources={ressources} onLie={onLie} />}
          {onglet === "systeme" && <Systeme lignes={r.clients} />}
        </>
      )}
    </section>
  );
}

export default function Keycloak() {
  const statut = useAsync<StatutKeycloak>(keycloakApi.statut, []);
  const inv = useAsync(keycloakApi.inventaire, []);
  // Le catalogue sert à choisir la ressource d'un lien ; sans lui, la saisie reste libre (le serveur valide).
  const diagram = useAsync(() => api.diagram().catch(() => null), []);
  const ressources = useMemo(() => Object.keys(diagram.data?.catalog.nodes ?? {}).sort(), [diagram.data]);
  const [lecture, setLecture] = useState(false);
  const [erreur, setErreur] = useState<string>();
  const lire = async () => {
    setLecture(true); setErreur(undefined);
    try { await keycloakApi.lire(); await inv.reload(); await statut.reload(); }
    catch (e) { setErreur((e as Error).message); }
    finally { setLecture(false); }
  };
  if (statut.error instanceof ApiError && statut.error.status === 404) return <div className="alert" data-testid="keycloak-inactif">La gestion des clients Keycloak n'est pas montée sur ce service.</div>;
  if (statut.error) return <div role="alert" className="alert alert-error">{statut.error.message}</div>;
  if (!statut.data) return <span className="loading loading-spinner" />;
  const s = statut.data;
  const peutLier = s.role_keycloak === "operateur" || s.role_keycloak === "admin";
  const inventaire = inv.data;
  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-2xl font-semibold">Keycloak</h1>
          <p className="text-base-content/70 text-sm">Clients de chaque realm couvert. Lecture seule : rien n'est écrit dans Keycloak depuis cette page.</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span className={`badge badge-sm ${s.mode === "off" ? "badge-ghost" : s.mode === "lecture" ? "badge-info badge-soft" : "badge-warning badge-soft"}`} data-testid="mode">mode {s.mode}</span>
          <span className="badge badge-sm badge-ghost gap-1" data-testid="role-keycloak"><ShieldCheck size={12} />droit Keycloak : {s.role_keycloak}</span>
          {inventaire && <span className="text-xs text-base-content/60" data-testid="lu-a">lu le {fmtDate(inventaire.lu_a)}</span>}
          <button className="btn btn-primary btn-sm" onClick={() => void lire()} disabled={lecture || s.mode === "off"} data-testid="lire">
            {lecture ? <span className="loading loading-spinner loading-xs" /> : <RefreshCw size={14} />} Lire Keycloak
          </button>
        </div>
      </div>
      {s.mode === "off" && <div className="alert text-sm" data-testid="mode-off">La fonctionnalité est désactivée (<code>DEPLOYER_KEYCLOAK_MODE=off</code>) : aucun appel n'est fait à Keycloak.</div>}
      {erreur && <div role="alert" className="alert alert-error text-sm" data-testid="erreur-lecture">{erreur}</div>}
      {inventaire?.problemes.map((p) => <div key={p} className="alert alert-warning text-sm" data-testid="probleme"><TriangleAlert size={15} />{p}</div>)}
      {!inventaire ? (
        s.mode !== "off" && <div className="alert text-sm" data-testid="pas-d-inventaire">Aucune lecture depuis le démarrage du service : « Lire Keycloak » relève les clients de chaque realm couvert.</div>
      ) : inventaire.realms.length === 0 ? (
        <div className="alert text-sm">Aucun realm couvert (voir le fichier central <code>keycloak.yaml</code> du dépôt).</div>
      ) : inventaire.realms.map((r) => <Realm key={r.realm} r={r} peutLier={peutLier} ressources={ressources} onLie={() => void lire()} />)}
    </div>
  );
}
