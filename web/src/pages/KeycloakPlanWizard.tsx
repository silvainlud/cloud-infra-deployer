// Assistant « Plan » (pleine page, jamais une modale) : 1 Choisir › 2 Vérifications › 3 Récapitulatif › 4 Résultat.
// Seul le détail d'une ligne (icône « i ») s'ouvre dans une modale. Rien n'est écrit avant « Appliquer » ; l'application envoie l'empreinte du
// plan complet et la liste des lignes cochées : le serveur recalcule, compare l'empreinte et n'écrit QUE ces lignes. Jamais de valeur de
// variable ni de secret à l'écran.
import KeycloakEtapes from "./KeycloakEtapes";
import { ClipboardCheck, ListChecks, PartyPopper, ArrowLeft, ArrowRight, Check, CircleAlert, CircleCheck, CircleSlash, CircleX, Clock, Hammer, Info, Trash2, Link2, Lock, PlusCircle, RotateCcw, ShieldAlert, ShieldCheck, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { ApiError } from "../api";
import StackIcon from "../components/StackIcon";
import { cleSuppression, confirmationSuppression, keycloakApi, type ActionPlan, type LignePlan, type LigneVariable, type PlanKeycloak } from "../keycloakApi";
import KeycloakDetailLigne from "./KeycloakDetailLigne";

const ETAPES = [{ label: "Choisir", icone: ListChecks }, { label: "Vérifications", icone: ShieldCheck }, { label: "Récapitulatif", icone: ClipboardCheck }, { label: "Résultat", icone: PartyPopper }] as const;
const SEUIL = 10;
const ACTIONS: Record<ActionPlan, { libelle: string; ton: string; Icone: typeof Lock }> = {
  creer: { libelle: "créer", ton: "badge-success", Icone: PlusCircle },
  mettre_a_jour: { libelle: "mettre à jour", ton: "badge-info", Icone: Hammer },
  conforme: { libelle: "conforme", ton: "badge-ghost", Icone: CircleCheck },
  adoption_requise: { libelle: "adopter", ton: "badge-warning", Icone: ShieldAlert },
  refuse: { libelle: "refusé", ton: "badge-error", Icone: Lock },
  supprimer_role: { libelle: "supprimer le rôle", ton: "badge-error", Icone: Trash2 },
};

const idLigne = (l: { realm: string; client_id: string }) => `${l.realm}/${l.client_id}`;
const idVar = (v: LigneVariable) => `${v.ressource}:${v.variable}`;
const ecrivable = (l: LignePlan) => l.action === "creer" || l.action === "mettre_a_jour";
function ressourceDe(l: LignePlan | undefined, v: LigneVariable[]): string {
  const m = l?.fichier.match(/src\/([^/]+)\/(.+?)(?:\/config)?\/keycloak\.yaml$/);
  return v[0]?.ressource ?? (m ? `${m[1]}/${m[2]}` : "");
}
function reste(expire: string, now: number) {
  const s = Math.max(0, Math.floor((new Date(expire).getTime() - now) / 1000));
  return { s, texte: `${Math.floor(s / 60)} min ${String(s % 60).padStart(2, "0")} s` };
}

interface Groupe { actionnable?: boolean; cle: string; realm: string; client_id: string; ligne?: LignePlan; vars: LigneVariable[] }
type Sort = "ok" | "echec" | "ignore";

export default function KeycloakPlanWizard({ mode, peut, admin = false, onFermer, onFait }: { mode: string; peut: boolean; admin?: boolean; onFermer: () => void; onFait: () => void }) {
  const [etape, setEtape] = useState(0);
  const [plan, setPlan] = useState<PlanKeycloak>();
  const [vars, setVars] = useState<LigneVariable[]>([]);
  const [chargement, setChargement] = useState(true);
  const [erreur, setErreur] = useState<string>();
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [detail, setDetail] = useState<{ ligne: LignePlan; vars: LigneVariable[] }>();
  const [now, setNow] = useState(Date.now());
  const [saisie, setSaisie] = useState("");
  const [forte, setForte] = useState(false);
  const [besoinForte, setBesoinForte] = useState(false);
  const [encours, setEncours] = useState(false);
  const [selSup, setSelSup] = useState<Set<string>>(new Set());
  const [confSup, setConfSup] = useState("");
  const [forteSup, setForteSup] = useState(false);
  const [supResultat, setSupResultat] = useState<{ ok: boolean; texte: string; code?: string }>();
  const [resultat, setResultat] = useState<{ sorts: Map<string, { sort: Sort; texte: string }>; echec?: string }>();

  const charger = async () => {
    setChargement(true); setErreur(undefined); setSel(new Set()); setSelSup(new Set()); setConfSup(""); setForteSup(false); setSupResultat(undefined); setEtape(0); setResultat(undefined); setSaisie(""); setForte(false);
    try {
      setPlan(await keycloakApi.planifier());
      setVars(await keycloakApi.variables().catch(() => []));
    } catch (e) { setErreur(e instanceof ApiError ? e.message : (e as Error).message); setPlan(undefined); }
    finally { setChargement(false); }
  };
  useEffect(() => { void charger(); }, []);
  useEffect(() => { const t = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(t); }, []);

  const groupes: Groupe[] = useMemo(() => {
    const m = new Map<string, Groupe>();
    for (const l of (plan?.lignes ?? []).filter((x) => x.action !== "supprimer_role")) m.set(idLigne(l), { cle: idLigne(l), realm: l.realm, client_id: l.client_id, ligne: l, vars: [] });
    for (const v of vars) {
      const k = `${v.realm}/${v.client_id}`;
      const g = m.get(k) ?? { cle: k, realm: v.realm, client_id: v.client_id, vars: [] };
      g.vars.push(v); m.set(k, g);
    }
    for (const g of m.values()) g.actionnable = (!!g.ligne && ecrivable(g.ligne)) || g.vars.some((v) => v.etat === "absent" || v.etat === "divergent");
    return [...m.values()].filter((g) => !(g.ligne?.action === "conforme" && g.vars.every((v) => v.etat === "ok"))).sort((a, b) => Number(b.actionnable) - Number(a.actionnable) || a.cle.localeCompare(b.cle));
  }, [plan, vars]);

  // Une variable est cochable si elle est à écrire, ou si elle suit la création du client (secret lisible une fois le client créé).
  const dependDeCreation = (g: Groupe, v: LigneVariable) => g.ligne?.action === "creer" && v.etat === "non_verifiable";
  const varCochable = (g: Groupe, v: LigneVariable) => v.etat === "absent" || v.etat === "divergent" || dependDeCreation(g, v);
  const ligneCochable = (g: Groupe) => !!g.ligne && ecrivable(g.ligne);
  const cochables = groupes.flatMap((g) => [...(ligneCochable(g) ? [idLigne(g.ligne!)] : []), ...g.vars.filter((v) => varCochable(g, v)).map(idVar)]);

  const bascule = (g: Groupe, id: string, estVar: boolean, v?: LigneVariable) => {
    const n = new Set(sel);
    if (n.has(id)) {
      n.delete(id);
      if (!estVar) for (const x of g.vars.filter((x) => dependDeCreation(g, x))) n.delete(idVar(x)); // décocher la création décoche ce qui en dépend
    } else {
      n.add(id);
      if (estVar && v && dependDeCreation(g, v) && g.ligne) n.add(idLigne(g.ligne)); // cocher l'injection exige la création
    }
    setSel(n);
  };

  const lignesSel = [...sel].filter((i) => !i.includes(":"));
  const varsSel = [...sel].filter((i) => i.includes(":"));
  const nbChangements = lignesSel.length;
  const exp = plan ? reste(plan.expire_a, now) : { s: 0, texte: "" };
  const expire = !!plan && exp.s === 0;
  const grand = nbChangements > SEUIL || besoinForte;
  const ecriture = mode === "ecriture";
  const bloquants = [!ecriture && `Mode ${mode} : l'application est désactivée (DEPLOYER_KEYCLOAK_MODE=ecriture requis).`, !peut && "Droit opérateur Keycloak requis.", expire && "Le plan a expiré : recalculez-le."].filter(Boolean) as string[];

  const appliquer = async () => {
    if (!plan) return;
    setEncours(true); setErreur(undefined);
    const sorts = new Map<string, { sort: Sort; texte: string }>();
    let echec: string | undefined;
    let appliques: string[] = [], ecrites: string[] = [];
    try {
      if (lignesSel.length) appliques = (await keycloakApi.appliquer(plan.empreinte, forte, lignesSel)).appliques;
      if (varsSel.length) ecrites = (await keycloakApi.injecter(varsSel)).ecrites;
    } catch (e) {
      echec = e instanceof ApiError ? e.message : (e as Error).message;
      if (e instanceof ApiError && (e.code === "plafond_journalier" || e.code === "confirmation_requise")) { setBesoinForte(true); setErreur(echec); setEncours(false); setEtape(2); return; }
    }
    for (const g of groupes) {
      if (g.ligne && ecrivable(g.ligne)) {
        const id = idLigne(g.ligne);
        if (!sel.has(id)) sorts.set(id, { sort: "ignore", texte: "non cochée" });
        else if (appliques.some((a) => a.endsWith(` ${id}`))) sorts.set(id, { sort: "ok", texte: "appliquée" });
        else sorts.set(id, { sort: "echec", texte: echec ?? "non appliquée" });
      }
      for (const v of g.vars.filter((x) => varCochable(g, x))) {
        const id = idVar(v);
        if (!sel.has(id)) sorts.set(id, { sort: "ignore", texte: "non cochée" });
        else if (ecrites.includes(id)) sorts.set(id, { sort: "ok", texte: "écrite" });
        else sorts.set(id, { sort: "echec", texte: echec ?? "non écrite" });
      }
    }
    setResultat({ sorts, echec }); setEncours(false); setEtape(3); onFait();
  };

  const suppressions = (plan?.lignes ?? []).filter((l) => l.action === "supprimer_role");
  const supChoisies = suppressions.filter((l) => selSup.has(cleSuppression(l)));
  const attendu = supChoisies.map(confirmationSuppression).sort().join("\n");
  const saisieSup = confSup.split("\n").map((x) => x.trim()).filter(Boolean).sort().join("\n");
  const supPret = admin && ecriture && !expire && supChoisies.length > 0 && attendu === saisieSup && (supChoisies.length <= SEUIL || forteSup);
  const supprimerRoles = async () => {
    if (!plan) return;
    setEncours(true); setSupResultat(undefined);
    try {
      const r = await keycloakApi.supprimerRoles(plan.empreinte, supChoisies.map(cleSuppression), saisieSup.split("\n"), forteSup);
      setSupResultat({ ok: true, texte: `${r.appliques.length} suppression(s) appliquée(s). Recalculez le plan.` }); onFait();
    } catch (e) { setSupResultat({ ok: false, texte: e instanceof ApiError ? e.message : (e as Error).message, code: e instanceof ApiError ? e.code : undefined }); }
    finally { setEncours(false); }
  };
  const sectionSuppressions = suppressions.length > 0 && (
    <section className="rounded-box border border-error/40 p-3 space-y-3" aria-label="Suppressions de rôles" data-testid="suppressions-roles">
      <h3 className="font-semibold flex items-center gap-2"><Trash2 size={16} className="text-error" />Suppressions de rôles <span className="badge badge-sm badge-error badge-soft">destructif</span></h3>
      <p className="text-xs text-base-content/70">Rôles (ou agrégats) présents dans Keycloak mais plus déclarés. Jamais cochés par défaut, jamais appliqués par le plan ordinaire. Supprimer un rôle retire aussi ses affectations existantes (lecture des affectations non disponible : impossible de les compter) et les agrégats qui l'incluent. Jamais de rôle de realm ni d'un client intégré.</p>
      <ul className="space-y-1.5">
        {suppressions.map((l) => { const k = cleSuppression(l); return (
          <li key={k} className="flex items-start gap-2 rounded-box px-2 py-1.5 hover:bg-base-200/60" data-testid="ligne-suppression-role">
            <input type="checkbox" className="checkbox checkbox-sm checkbox-error mt-0.5" disabled={!admin} style={{ cursor: admin ? "pointer" : "not-allowed" }} checked={selSup.has(k)} aria-label={`Supprimer ${confirmationSuppression(l)} de ${l.client_id}`}
              onChange={() => { const n = new Set(selSup); if (n.has(k)) n.delete(k); else n.add(k); setSelSup(n); }} data-testid={`coche-sup-${l.client_id}-${confirmationSuppression(l)}`} />
            <span className="min-w-0 flex-1"><span className="badge badge-sm gap-1 badge-soft badge-error"><Trash2 size={11} />{l.agrege ? "retirer l'agrégat" : "supprimer le rôle"}</span> <span className="font-mono text-xs">{l.client_id} · {confirmationSuppression(l)}</span>
              {l.raison && <span className="block text-xs text-base-content/60">{l.raison}</span>}</span>
            <button type="button" className="btn btn-ghost btn-xs btn-square" aria-label="Détail de la suppression" onClick={() => setDetail({ ligne: l, vars: [] })}><Info size={14} /></button>
          </li>); })}
      </ul>
      {!admin && <p className="text-xs text-base-content/60">Droit administrateur Keycloak requis pour supprimer.</p>}
      {admin && supChoisies.length > 0 && (
        <div className="space-y-2">
          <label className="block text-sm">Retapez les rôles à supprimer, un par ligne (<span className="font-mono text-xs">{attendu.split("\n").join(" · ")}</span>)
            <textarea className="textarea textarea-bordered w-full mt-1 font-mono text-xs" rows={Math.min(6, supChoisies.length + 1)} value={confSup} onChange={(e) => setConfSup(e.target.value)} data-testid="confirmation-suppression-roles" /></label>
          {supChoisies.length > SEUIL && <label className="flex items-center gap-2 text-sm"><input type="checkbox" className="checkbox checkbox-sm" checked={forteSup} onChange={(e) => setForteSup(e.target.checked)} />Je confirme plus de {SEUIL} suppressions</label>}
          <button className="btn btn-error btn-sm gap-1.5" disabled={!supPret || encours} style={{ cursor: !supPret || encours ? "not-allowed" : "pointer" }} onClick={() => void supprimerRoles()} data-testid="supprimer-roles"><Trash2 size={14} />Supprimer {supChoisies.length} rôle(s)</button>
        </div>
      )}
      {supResultat && <div role="alert" className={`alert ${supResultat.ok ? "alert-success" : "alert-error"} text-sm`} data-testid="supprimer-roles-resultat">{supResultat.ok ? <CircleCheck size={16} /> : <CircleX size={16} />}<span className="flex-1">{supResultat.texte}</span>{supResultat.code === "validation_supplementaire_requise" && <a className="btn btn-sm" href="/auth/login?reauth=1">Se reconnecter</a>}</div>}
    </section>
  );

  const cartes = groupes.map((g) => {
    const res = ressourceDe(g.ligne, g.vars);
    const a = g.ligne ? ACTIONS[g.ligne.action] : undefined;
    const lc = ligneCochable(g);
    return (
      <li key={g.cle} className="rounded-box border border-base-300 bg-base-100 p-3 space-y-2" data-testid="carte-plan" data-client={g.client_id}>
        <div className="flex items-center gap-3">
          <div className="grid place-items-center size-10 rounded-xl bg-base-200 ring-1 ring-base-300 shrink-0" aria-hidden><StackIcon stack={res || g.client_id} server={res.split("/")[0]} size={20} /></div>
          <div className="min-w-0 flex-1">
            <div className="font-semibold leading-tight truncate">{g.client_id}</div>
            <div className="text-xs text-base-content/60 truncate">{g.realm}{res && <> · <span className="font-mono">{res}</span></>}</div>
          </div>
          {g.ligne && <button type="button" className="btn btn-ghost btn-sm btn-square" aria-label={`Détail du changement pour ${g.client_id}`} onClick={() => setDetail({ ligne: g.ligne!, vars: g.vars })} data-testid={`info-${g.client_id}`}><Info size={16} /></button>}
        </div>
        {g.ligne && a && (
          <label className={`flex items-start gap-2 rounded-box px-2 py-1.5 ${lc ? "cursor-pointer hover:bg-base-200/60" : "opacity-60"}`}>
            <input type="checkbox" className="checkbox checkbox-sm checkbox-primary mt-0.5" disabled={!lc} checked={sel.has(idLigne(g.ligne))} onChange={() => bascule(g, idLigne(g.ligne!), false)} data-testid={`coche-${g.client_id}`} />
            <span className="min-w-0 flex-1">
              <span className={`badge badge-sm gap-1 badge-soft ${a.ton}`}><a.Icone size={11} />{a.libelle}</span>
              {g.ligne.raison && <span className="block text-xs text-base-content/70 mt-0.5">{g.ligne.raison}</span>}
              {g.ligne.action === "adoption_requise" && <span className="block text-xs text-base-content/60 mt-0.5">Le client existe déjà : l'adoption passe par son assistant dédié (administrateur, connexion récente), pas par ce plan.</span>}
              {g.ligne.ecarts.length > 0 && <span className="block text-xs text-base-content/60 mt-0.5">{g.ligne.ecarts.map((e) => e.champ).join(", ")}</span>}
            </span>
          </label>
        )}
        {g.vars.length > 0 && (
          <ul className="space-y-1">
            {g.vars.map((v) => {
              const c = varCochable(g, v);
              const adopt = g.ligne?.action === "adoption_requise";
              return (
                <li key={idVar(v)}>
                  <label className={`flex items-start gap-2 rounded-box px-2 py-1.5 ${c ? "cursor-pointer hover:bg-base-200/60" : "opacity-60"}`}>
                    <input type="checkbox" className="checkbox checkbox-sm checkbox-primary mt-0.5" disabled={!c || adopt} checked={sel.has(idVar(v))} onChange={() => bascule(g, idVar(v), true, v)} data-testid={`coche-var-${g.client_id}-${v.variable}`} />
                    <span className="min-w-0 flex-1">
                      <span className="badge badge-sm gap-1 badge-soft badge-secondary"><Link2 size={11} />variable à injecter</span> <span className="font-mono text-xs">{v.variable}</span>
                      <span className="block text-xs text-base-content/60">{v.ressource} · {v.etat === "absent" ? "absente de Coolify" : v.etat === "divergent" ? "valeur différente" : v.etat === "non_verifiable" ? "non vérifiable" : v.etat === "illisible" ? "présente, valeur masquée" : "identique"}{dependDeCreation(g, v) && " · suit la création du client (cocher ceci coche la création)"}{adopt && " · adoptez d'abord le client"}</span>
                      {!c && v.etat !== "ok" && <span className="block text-xs text-base-content/60">{v.motif}</span>}
                    </span>
                  </label>
                </li>
              );
            })}
          </ul>
        )}
      </li>
    );
  });

  const fait = groupes.flatMap((g) => [...(g.ligne && sel.has(idLigne(g.ligne)) ? [{ id: idLigne(g.ligne), texte: `${ACTIONS[g.ligne.action].libelle} le client ${g.client_id} (${g.realm})` }] : []), ...g.vars.filter((v) => sel.has(idVar(v))).map((v) => ({ id: idVar(v), texte: `écrire ${v.variable} dans ${v.ressource}` }))]);
  const pasFait = groupes.flatMap((g) => [...(g.ligne && ecrivable(g.ligne) && !sel.has(idLigne(g.ligne)) ? [{ id: idLigne(g.ligne), texte: `${ACTIONS[g.ligne.action].libelle} ${g.client_id} (non coché)` }] : []), ...(g.ligne && !ecrivable(g.ligne) && g.ligne.action !== "conforme" ? [{ id: idLigne(g.ligne), texte: `${ACTIONS[g.ligne.action].libelle} ${g.client_id} : ${g.ligne.raison ?? "hors de ce plan"}` }] : []), ...g.vars.filter((v) => !sel.has(idVar(v)) && v.etat !== "ok").map((v) => ({ id: idVar(v), texte: `${v.variable} sur ${v.ressource} (non cochée ou non écrivable)` }))]);
  const parRessource = new Map<string, string[]>();
  for (const v of vars.filter((x) => sel.has(idVar(x)))) parRessource.set(v.ressource, [...(parRessource.get(v.ressource) ?? []), v.variable]);

  return (
    <section className="max-w-3xl mx-auto space-y-5 keycloak-page" data-testid="assistant-plan">
      <button type="button" className="btn btn-ghost btn-sm gap-1.5" onClick={onFermer}><ArrowLeft size={14} />Retour aux realms</button>
      <KeycloakEtapes etapes={ETAPES} courante={etape} libelle="Étapes du plan" />
      {erreur && <div role="alert" className="alert alert-error text-sm" data-testid="plan-erreur"><CircleX size={16} /><span className="flex-1">{erreur}</span><button className="btn btn-sm" onClick={() => void charger()}>Réessayer</button></div>}
      {chargement && <div className="flex items-center gap-2 text-sm text-base-content/70"><span className="loading loading-spinner loading-sm" />Calcul du plan : lecture des keycloak.yaml et de Keycloak (rien n'est écrit)…</div>}

      {!chargement && plan && etape === 0 && (
        <div className="space-y-3" data-testid="etape-choisir">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="font-semibold">Choisir les changements</h2>
            <span className="text-sm text-base-content/70" data-testid="compteur">{sel.size} sur {cochables.length} sélectionnée{cochables.length > 1 ? "s" : ""}</span>
            <div className="ml-auto flex gap-1.5">
              <button className="btn btn-xs btn-soft" onClick={() => setSel(new Set(cochables))} disabled={cochables.length === 0} data-testid="tout">Tout sélectionner</button>
              <button className="btn btn-xs btn-ghost" onClick={() => setSel(new Set())} disabled={sel.size === 0} data-testid="rien">Rien</button>
            </div>
          </div>
          {groupes.length === 0 ? <p className="text-sm text-base-content/70 flex items-center gap-2" data-testid="plan-vide"><CircleCheck size={16} className="text-success" />Rien à faire : Keycloak et Coolify sont conformes au dépôt.</p> : <ul className="space-y-3">{cartes}</ul>}
          {sectionSuppressions}
          <div className="flex gap-2 pt-1"><button className="btn btn-primary" disabled={sel.size === 0} onClick={() => setEtape(1)} data-testid="suivant">Vérifier<ArrowRight size={16} /></button><button className="btn btn-ghost" onClick={onFermer}>Annuler</button></div>
        </div>
      )}

      {!chargement && plan && etape === 1 && (
        <div className="space-y-3" data-testid="etape-verifications">
          <h2 className="font-semibold">Vérifications</h2>
          <ul className="space-y-2 text-sm">
            <li className="flex items-start gap-2">{ecriture ? <ShieldCheck size={16} className="mt-0.5 text-success" /> : <CircleX size={16} className="mt-0.5 text-error" />}<span>Mode : <strong>{mode}</strong>{!ecriture && " — la sélection est possible, l'application est refusée tant que DEPLOYER_KEYCLOAK_MODE n'est pas ecriture."}</span></li>
            <li className="flex items-start gap-2">{peut ? <ShieldCheck size={16} className="mt-0.5 text-success" /> : <CircleX size={16} className="mt-0.5 text-error" />}<span>Droit opérateur Keycloak {peut ? "présent" : "absent"}.</span></li>
            <li className="flex items-start gap-2" data-testid="peremption">{expire ? <CircleX size={16} className="mt-0.5 text-error" /> : <Clock size={16} className="mt-0.5 text-info" />}<span>{expire ? "Plan expiré." : <>Plan valable encore <strong>{exp.texte}</strong> (empreinte <code>{plan.empreinte.slice(0, 8)}</code>). Le serveur le recalcule et refuse si le dépôt ou Keycloak ont changé.</>}</span></li>
            <li className="flex items-start gap-2">{grand ? <TriangleAlert size={16} className="mt-0.5 text-ambre" /> : <ShieldCheck size={16} className="mt-0.5 text-success" />}<span>{nbChangements} changement(s) de client sélectionné(s) (seuil {SEUIL}){grand ? " : une confirmation forte sera demandée." : "."} Un plafond journalier d'écritures s'applique aussi.</span></li>
            {varsSel.some((i) => { const v = vars.find((x) => idVar(x) === i); const g = groupes.find((x) => x.client_id === v?.client_id); return v && g && dependDeCreation(g, v); }) && <li className="flex items-start gap-2"><Link2 size={16} className="mt-0.5 text-info" /><span>Dépendance : certaines variables suivent la création de leur client ; la création est cochée et sera faite avant leur écriture.</span></li>}
            {groupes.some((g) => g.ligne?.action === "adoption_requise") && <li className="flex items-start gap-2"><CircleAlert size={16} className="mt-0.5 text-ambre" /><span>Des clients attendent une adoption : hors de ce plan (assistant d'adoption, administrateur, connexion de moins de 10 minutes).</span></li>}
            {vars.some((v) => v.etat === "non_verifiable" || v.etat === "illisible") && <li className="flex items-start gap-2"><CircleAlert size={16} className="mt-0.5 text-ambre" /><span>Certaines variables ne sont pas vérifiables (secret non lu, valeur masquée) : elles ne sont pas réécrites.</span></li>}
          </ul>
          {bloquants.map((b) => <div key={b} role="alert" className="alerte-ambre text-sm"><TriangleAlert size={16} />{b}</div>)}
          <div className="flex gap-2"><button className="btn btn-ghost" onClick={() => setEtape(0)}><ArrowLeft size={16} />Retour</button>{expire && <button className="btn" onClick={() => void charger()}><RotateCcw size={16} />Recalculer</button>}<button className="btn btn-primary" disabled={expire} onClick={() => setEtape(2)} data-testid="suivant">Récapitulatif<ArrowRight size={16} /></button></div>
        </div>
      )}

      {!chargement && plan && etape === 2 && (
        <div className="space-y-4" data-testid="etape-recap">
          <h2 className="font-semibold">Récapitulatif</h2>
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="rounded-box border border-success/40 p-3 space-y-1" data-testid="sera-fait"><h3 className="text-sm font-medium flex items-center gap-1.5"><Check size={14} className="text-success" />Sera fait ({fait.length})</h3><ul className="text-xs space-y-0.5">{fait.map((f) => <li key={f.id}>{f.texte}</li>)}</ul></div>
            <div className="rounded-box border border-base-300 p-3 space-y-1" data-testid="ne-sera-pas-fait"><h3 className="text-sm font-medium flex items-center gap-1.5"><CircleSlash size={14} className="text-base-content/60" />Ne sera pas fait ({pasFait.length})</h3><ul className="text-xs text-base-content/70 space-y-0.5">{pasFait.length === 0 ? <li>Rien d'écarté.</li> : pasFait.map((f) => <li key={f.id}>{f.texte}</li>)}</ul></div>
          </div>
          {parRessource.size > 0 && (
            <div className="rounded-box border border-base-300 p-3 space-y-1" data-testid="impact-coolify"><h3 className="text-sm font-medium">Impact sur Coolify (noms seulement, jamais de valeur)</h3>
              <ul className="text-xs space-y-0.5">{[...parRessource].map(([r, n]) => <li key={r}><span className="font-mono">{r}</span> : {n.join(", ")} — pas de redéploiement</li>)}</ul></div>
          )}
          <label className="block text-sm">Tapez les 8 premiers caractères de l'empreinte (<code>{plan.empreinte.slice(0, 8)}</code>) pour confirmer
            <input className="input input-bordered w-full sm:max-w-xs mt-1 font-mono" value={saisie} onChange={(e) => setSaisie(e.target.value.trim())} data-testid="plan-confirmation" />
          </label>
          {grand && <label className="flex items-center gap-2 text-sm"><input type="checkbox" className="checkbox checkbox-sm checkbox-primary" checked={forte} onChange={(e) => setForte(e.target.checked)} data-testid="plan-forte" />Confirmation forte : seuil de changements ou plafond journalier dépassé</label>}
          <div className="flex gap-2"><button className="btn btn-ghost" onClick={() => setEtape(1)}><ArrowLeft size={16} />Retour</button>
            <button className="btn btn-primary" disabled={!ecriture || !peut || expire || encours || saisie !== plan.empreinte.slice(0, 8) || (grand && !forte)} onClick={() => void appliquer()} data-testid="appliquer-plan">{encours ? <span className="loading loading-spinner loading-sm" /> : <Check size={16} />}Appliquer la sélection</button></div>
        </div>
      )}

      {etape === 3 && resultat && (
        <div className="space-y-3" data-testid="etape-resultat">
          <h2 className="font-semibold">Résultat</h2>
          {resultat.echec && <div role="alert" className="alert alert-error text-sm"><CircleX size={16} />{resultat.echec}</div>}
          <ul className="space-y-2">
            {[...resultat.sorts].filter(([, s]) => s.sort !== "ignore").map(([id, s]) => {
              const g = groupes.find((x) => id.startsWith(`${x.cle}`) || id.includes(`:${x.vars.find((v) => idVar(v) === id)?.variable}`));
              const res = id.includes(":") ? id.split(":")[0] : ressourceDe(g?.ligne, g?.vars ?? []);
              return (
                <li key={id} className="flex items-center gap-2 rounded-box border border-base-300 p-2 text-sm" data-testid="resultat-ligne" data-sort={s.sort}>
                  {s.sort === "ok" ? <CircleCheck size={16} className="text-success" /> : <CircleX size={16} className="text-error" />}
                  <span className="font-mono text-xs flex-1 truncate">{id}</span><span className="text-xs">{s.texte}</span>
                  {res && <Link className="link link-hover text-xs" to={`/diagramme?focus=${encodeURIComponent(res)}`}>{res}</Link>}
                </li>
              );
            })}
            <li className="text-xs text-base-content/60">{[...resultat.sorts.values()].filter((s) => s.sort === "ignore").length} ligne(s) ignorée(s) (non cochées).</li>
          </ul>
          <div className="flex gap-2"><button className="btn btn-primary" onClick={() => void charger()} data-testid="reprendre-plan"><RotateCcw size={16} />Reprendre (recalculer le plan)</button><button className="btn btn-ghost" onClick={onFermer}>Terminer</button></div>
        </div>
      )}
      {detail && <KeycloakDetailLigne ligne={detail.ligne} variables={detail.vars.filter((v) => v.etat !== "ok")} onFermer={() => setDetail(undefined)} />}
    </section>
  );
}
