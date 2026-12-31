// Page « Liens Coolify » : son brouillon et sa pull request lui sont propres. Liaisons stack ↔ Coolify : état de chaque .coolify.yaml contre ce que Coolify déclare (lecture seule), correction proposée, brouillon.
import { CircleCheck, CloudOff, Link2, FileQuestion, FileX, ExternalLink, GitPullRequest, ListChecks, Search, SearchX, TriangleAlert, Undo2, Wrench } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { api, ApiError } from "../api";
import DiffView, { lineDiff } from "../components/DiffView";
import IconeTooltip from "../components/IconeTooltip";
import CarteStack, { type TonCarte } from "../components/CarteStack";
import StackIcon from "../components/StackIcon";
import Tiroir from "../components/Tiroir";
import { equipeLabel } from "../format";
import type { LienEtat, LienStack, Me } from "../types";
import EnTete, { type Pastille } from "../components/EnTete";
import { EtatVide } from "../components/PageHero";
import { BarreBrouillon } from "../components/ValidationBrouillon";
import { useAsync } from "../hooks";

const ETAT: Record<LienEtat, { label: string; detail: string; icon: typeof CircleCheck; tone: "ok" | "warn" | "bad" | "muted"; border: string }> = {
  lie: { label: "Lié", detail: "le .coolify.yaml correspond à la ressource Coolify", icon: CircleCheck, tone: "ok", border: "ui-ok" },
  manquant: { label: "Liaison manquante", detail: "aucune entrée .coolify.yaml pour cette stack", icon: FileQuestion, tone: "warn", border: "ui-examiner" },
  incoherent: { label: "Incohérent avec Coolify", detail: "le fichier diffère de ce que Coolify déclare", icon: TriangleAlert, tone: "bad", border: "ui-erreur" },
  illisible: { label: "Fichier illisible", detail: "le .coolify.yaml ne respecte pas le schéma", icon: FileX, tone: "bad", border: "ui-erreur" },
  non_verifiable: { label: "Non vérifiable", detail: "l'API Coolify de l'équipe n'a pas pu être lue", icon: CloudOff, tone: "muted", border: "ui-neutre" },
};
type Filter = "tous" | "a_corriger" | "lies";

function Card({ s, canEdit, busy, onDraft, onLier }: { s: LienStack; canEdit: boolean; busy: boolean; onDraft: (a: "ajouter" | "retirer") => void; onLier: () => void }) {
  const e = ETAT[s.etat];
  const p = s.proposition;
  const why = !canEdit ? "Droit d'opération requis" : !p ? "Aucune correction proposable (ambiguïté ou ressource introuvable dans Coolify)" : "";
  return (
    <div className={`card bg-base-100 border border-base-300 ui-carte ui-statique ui-entree ${s.attente ? "ui-neutre" : e.border}`} data-testid="carte-lien" data-stack={s.stack} data-etat={s.attente ? "en_cours" : s.etat} aria-busy={!!s.attente}>
      <div className="card-body gap-2 p-4">
        <div className="flex items-center gap-2">
          <StackIcon stack={s.stack} server={s.serveur} />
          <h3 className="font-mono text-sm font-semibold flex-1 truncate" title={s.stack}>{s.stack}</h3>
          {s.attente
            ? <span className="loading loading-spinner loading-xs" role="status" aria-label="Lecture de Coolify en cours" data-testid="lien-en-cours" />
            : <IconeTooltip icon={e.icon} tone={e.tone} size={18} label={e.label} detail={e.detail} testId="etat-lien" data={{ etat: s.etat }} />}
        </div>
        {s.attente && (
          <div className="space-y-2" data-testid="squelette">
            <div className="skeleton h-3 w-3/4" />
            <div className="skeleton h-3 w-1/2" />
            <div className="text-xs text-base-content/60">{s.attente === "*" ? "Recherche de la ressource Coolify…" : `Lecture de Coolify (équipe ${equipeLabel(s.attente)})…`}</div>
          </div>
        )}
        {s.ressource && <div className="text-xs text-base-content/70">Ressource <code>{s.ressource.nom || s.ressource.uuid}</code> · {s.ressource.type} · équipe {equipeLabel(s.equipe ?? "")}</div>}
        {s.anomalies.length > 0 && (
          <ul className="text-xs space-y-1" data-testid="anomalies">
            {s.anomalies.map((a) => (
              <li key={a.code} className="flex gap-1.5 items-start" data-code={a.code}>
                <TriangleAlert size={13} className={`mt-0.5 shrink-0 ${a.gravite === "erreur" ? "text-error" : "text-warning"}`} /> <span>{a.message}</span>
              </li>
            ))}
          </ul>
        )}
        {s.candidats.length > 0 && !p && (
          <div className="text-xs text-base-content/70" data-testid="candidats">Candidats Coolify : {s.candidats.map((c) => `${c.nom} (${c.score})`).join(", ")}</div>
        )}
        {p && (
          <details className="space-y-1" data-testid="proposition" open={s.brouillon === "en_attente"}>
            <summary className="cursor-pointer text-xs font-medium inline-flex items-center gap-1"><Wrench size={12} /> {p.explication}</summary>
            <div className="text-xs text-base-content/60"><code>{p.fichier}</code>{p.avant === null ? " (nouveau fichier)" : ""}</div>
            <DiffView diff={lineDiff(p.avant, p.apres)} testId="diff-lien" />
          </details>
        )}
        <div className={`card-actions items-center justify-between mt-1 ${s.attente ? "hidden" : ""}`}>
          <span className="text-xs">
            {s.brouillon === "en_attente" && <span className="badge badge-primary badge-soft badge-sm" data-testid="dans-brouillon">Dans le brouillon</span>}
            {s.brouillon === "obsolete" && <span className="badge badge-warning badge-sm" data-testid="brouillon-obsolete">Brouillon obsolète</span>}
            {s.brouillon === "propose" && (s.pr ? <a className="link inline-flex items-center gap-1" href={s.pr} target="_blank" rel="noreferrer" data-testid="pr-lien">Pull request proposée <ExternalLink size={11} /></a> : <span className="badge badge-ghost badge-sm" data-testid="deja-propose">Déjà proposée</span>)}
          </span>
          {s.brouillon === "en_attente" || s.brouillon === "obsolete" ? (
            <button className="btn btn-ghost btn-xs" disabled={!canEdit || busy} onClick={() => onDraft("retirer")} data-testid="retirer"><Undo2 size={13} /> Retirer du brouillon</button>
          ) : s.brouillon !== "propose" ? (
            <span className="inline-flex gap-1">
              {s.etat !== "illisible" && (
                <span className="tooltip tooltip-left" data-tip={canEdit ? "Lier à la main : équipe, projet, environnement, ressource" : "Droit d'opération requis"} title={canEdit ? "Lier à la main : équipe, projet, environnement, ressource" : "Droit d'opération requis"}>
                  <button className="btn btn-ghost btn-xs" disabled={!canEdit || busy} onClick={onLier} data-testid="choisir"><ListChecks size={13} /> Lier…</button>
                </span>
              )}
              {p && (
                <span className="tooltip tooltip-left" data-tip={why} title={why}>
                  <button className="btn btn-primary btn-xs" disabled={!canEdit || busy} onClick={() => onDraft("ajouter")} data-testid="ajouter"><GitPullRequest size={13} /> Ajouter au brouillon</button>
                </span>
              )}
            </span>
          ) : null}
        </div>
      </div>
    </div>
  );
}

// Stack déjà liée et sans action à mener : une ligne suffit.
// Regroupe par stack mère : « <serveur>/<mère>/<sous-stack> » (le préfixe serveur est facultatif). Les groupes à examiner passent en premier.
function groupesDe(l: LienStack[]) {
  const m = new Map<string, LienStack[]>();
  for (const s of l) {
    const parts = s.stack.split("/").filter(Boolean);
    if (parts[0] === s.serveur) parts.shift();
    const nom = parts[0] ?? s.stack;
    m.set(nom, [...(m.get(nom) ?? []), s]);
  }
  const urgence = (g: LienStack[]) => Math.min(...g.map((s) => (s.attente ? 3 : RANG[s.etat])));
  return [...m.entries()].map(([nom, stacks]) => ({ nom, stacks: stacks.sort((a, b) => RANG[a.etat] - RANG[b.etat] || a.stack.localeCompare(b.stack)) }))
    .sort((a, b) => urgence(a.stacks) - urgence(b.stacks) || a.nom.localeCompare(b.nom));
}
function CarteGroupe({ g, onOpen }: { g: { nom: string; stacks: LienStack[] }; onOpen: () => void }) {
  const attente = g.stacks.some((s) => s.attente);
  const pire = g.stacks.reduce((m, s) => (RANG[s.etat] < RANG[m] ? s.etat : m), "lie" as LienEtat);
  const aExaminer = g.stacks.filter((s) => s.attente || s.etat !== "lie").length;
  const brouillon = g.stacks.filter((s) => s.brouillon === "en_attente").length;
  const serveur = g.stacks[0].serveur;
  return (
    <CarteStack id={`${serveur}-${g.nom}`} testId="groupe-stack" data={{ groupe: g.nom }}
      icone={<StackIcon stack={g.nom} server={serveur} size={26} />} titre={g.nom} onOpen={onOpen}
      sousTitre={<><span className="font-mono">{serveur}</span> · {g.stacks.length} stack{g.stacks.length > 1 ? "s" : ""}</>}
      accent={attente ? "ui-neutre" : (ETAT[pire].border as TonCarte)} chargement={attente}
      alerte={!attente && g.stacks.some((s) => s.etat === "incoherent" || s.etat === "illisible")} diagramme={`${serveur}/${g.nom}`}
      corps={
        <ul className="space-y-1.5">
          {g.stacks.map((s) => {
            const es = ETAT[s.etat], Ic = es.icon;
            const ton = { ok: "text-success", warn: "text-warning", bad: "text-error", muted: "text-base-content/50" }[es.tone];
            return (
              <li key={s.stack} className="flex items-center gap-2 text-xs min-w-0">
                {s.attente ? <span className="loading loading-spinner loading-xs shrink-0" /> : <Ic size={14} className={`shrink-0 ${ton}`} aria-hidden />}
                <span className="font-mono truncate flex-1" title={s.stack}>{s.stack.split("/").slice(-1)[0]}</span>
                <span className="text-base-content/60 shrink-0">{s.attente ? "lecture…" : es.label}</span>
              </li>
            );
          })}
        </ul>
      }
      pied={<>
        {attente ? <span className="ui-pastille" data-ton="neutre">lecture en cours</span>
          : aExaminer > 0 ? <span className="ui-pastille" data-ton="warn">{aExaminer} à examiner</span>
          : <span className="ui-pastille" data-ton="ok"><CircleCheck size={11} />tout est lié</span>}
        {brouillon > 0 && <span className="ui-pastille" data-ton="info"><GitPullRequest size={11} />{brouillon} au brouillon</span>}
        <span className="ml-auto text-xs text-base-content/50">Détails →</span>
      </>} />
  );
}
const RANG: Record<LienEtat, number> = { incoherent: 0, illisible: 1, manquant: 2, non_verifiable: 3, lie: 4 };

type EtatEquipe = "en_cours" | "ok" | "erreur";

export default function CoolifyLiens({ me }: { me: Me }) {
  const nav = useNavigate();
  const [info, setInfo] = useState<string | undefined>((useLocation().state as { info?: string } | null)?.info);
  const suivi = useAsync(api.liensSuivi, [], () => 20000);
  const [stacks, setStacks] = useState<LienStack[]>();
  const [equipes, setEquipes] = useState<Record<string, EtatEquipe>>({});
  const [illisibles, setIllisibles] = useState<Record<string, string>>({});
  const [erreurs, setErreurs] = useState<Record<string, string>>({});
  const [fatal, setFatal] = useState<string>();
  const [filter, setFilter] = useState<Filter>("tous");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState<string>();
  const [ouvert, setOuvert] = useState<string>();
  const [err, setErr] = useState<string>();
  const token = useRef(0);
  const known = useRef<{ equipes: string[]; manquantes: boolean } | undefined>(undefined);

  // Fusionne des cartes complétées par une étape dans la liste (par stack).
  const merge = (list: LienStack[]) => setStacks((cur) => (cur ? cur.map((c) => list.find((n) => n.stack === c.stack) ?? c) : cur));

  // Étape Coolify d'une équipe puis des stacks sans fichier ; une équipe en erreur (429…) n'arrête pas les autres.
  const steps = useCallback(async (tk: number, eq: string[], manquantes: boolean) => {
    setEquipes(Object.fromEntries(eq.map((t) => [t, "en_cours" as EtatEquipe])));
    setErreurs({});
    await Promise.all(eq.map(async (t) => {
      try {
        const r = await api.conformiteEtape(t);
        if (tk !== token.current) return;
        merge(r.stacks);
        setIllisibles((cur) => ({ ...Object.fromEntries(Object.entries(cur).filter(([k]) => k !== t)), ...r.equipes_illisibles }));
        setEquipes((cur) => ({ ...cur, [t]: "ok" }));
      } catch (e) {
        if (tk !== token.current) return;
        setErreurs((cur) => ({ ...cur, [t]: e instanceof ApiError ? e.message : String(e) }));
        setEquipes((cur) => ({ ...cur, [t]: "erreur" }));
        setStacks((cur) => cur?.map((c) => (c.attente === t ? { ...c, attente: undefined, etat: "non_verifiable" } : c)));
      }
    }));
    if (tk !== token.current || !manquantes) return;
    try { merge((await api.conformiteEtape()).stacks); } catch { setStacks((cur) => cur?.map((c) => (c.attente === "*" ? { ...c, attente: undefined } : c))); }
  }, []);

  const load = useCallback(async (initial: boolean) => {
    const tk = ++token.current;
    try {
      if (initial || !known.current) {
        const l = await api.conformiteLocal();
        if (tk !== token.current) return;
        known.current = { equipes: l.equipes, manquantes: l.manquantes };
        setStacks(l.stacks); setFatal(undefined);
      }
      await steps(tk, known.current.equipes, known.current.manquantes);
    } catch (e) { if (tk === token.current) setFatal(e instanceof ApiError ? e.message : String(e)); }
  }, [steps]);

  // Premier affichage et changement de version : stacks locales tout de suite, Coolify ensuite.
  useEffect(() => { load(true); return () => { token.current++; }; }, [load]);

  if (!stacks) return fatal
    ? <div role="alert" className="alert alert-error">{fatal}</div>
    : <div className="space-y-3" data-testid="chargement-liens" aria-busy="true">{[0, 1, 2].map((i) => <div key={i} className="skeleton h-20 w-full" />)}</div>;
  const draft = async (stack: string, a: "ajouter" | "retirer", r?: { equipe: string; uuid: string }) => {
    setBusy(stack); setErr(undefined);
    try {
      await api.conformiteBrouillon(stack, a, r);
      // Tout de suite sur la carte ; les étapes Coolify (mises en cache côté serveur) confirment ensuite.
      setStacks((cur) => cur?.map((c) => (c.stack === stack ? { ...c, brouillon: a === "ajouter" ? "en_attente" : null } : c)));
      setInfo(`« ${stack} » ajoutée au brouillon.`); suivi.reload(); load(false);
    } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setBusy(undefined); }
  };
  // L'assistant de liaison est une page : la file des stacks est dans l'adresse.
  const lier = (l: LienStack[]) => nav(`/liens-coolify/lier?${new URLSearchParams(l.map((x) => ["stack", x.stack])).toString()}`);
  const aLier = stacks.filter((s) => !s.attente && s.brouillon !== "en_attente" && s.brouillon !== "propose" && (s.etat === "manquant" || s.etat === "incoherent"));
  const needle = text.trim().toLowerCase();
  const pending = (s: LienStack) => !!s.attente;
  const isFix = (s: LienStack) => !pending(s) && s.etat !== "lie";
  const match = (s: LienStack) => filter === "tous" || (filter === "lies" ? !pending(s) && s.etat === "lie" : isFix(s));
  const shown = stacks.filter((s) => match(s) && (!needle || s.stack.toLowerCase().includes(needle)));
  const [srvOuvert, nomOuvert] = (ouvert ?? "").split("\u0000");
  const tiroir = ouvert ? groupesDe(stacks.filter((x) => x.serveur === srvOuvert)).find((g) => g.nom === nomOuvert) : undefined;
  const servers = [...new Set(shown.map((s) => s.serveur))].sort();
  const done = stacks.filter((s) => !pending(s));
  const n = (e: LienEtat) => done.filter((s) => s.etat === e).length;
  const enCours = stacks.length - done.length;
  const count = (f: Filter) => stacks.filter((s) => f === "tous" || (f === "lies" ? !pending(s) && s.etat === "lie" : isFix(s))).length;
  const brouillon = suivi.data?.total ?? stacks.filter((x) => x.brouillon === "en_attente").length;
  const pastilles: Pastille[] = [
    { id: "liees", label: "liées", valeur: n("lie"), ton: "ok", testId: "resume-liens" },
    ...(n("manquant") > 0 ? [{ id: "manquantes", label: "manquantes", valeur: n("manquant"), ton: "warn" as const }] : []),
    ...(n("incoherent") > 0 ? [{ id: "incoherentes", label: "incohérentes", valeur: n("incoherent"), ton: "bad" as const }] : []),
    ...(n("illisible") > 0 ? [{ id: "illisibles", label: "illisibles", valeur: n("illisible"), ton: "bad" as const }] : []),
    ...(n("non_verifiable") > 0 ? [{ id: "non-verifiables", label: "non vérifiables", valeur: n("non_verifiable") }] : []),
    ...(enCours > 0 ? [{ id: "en-cours", label: "en lecture", valeur: enCours, ton: "info" as const, chargement: true, testId: "resume-en-cours" }] : []),
    { id: "coolify", label: "au brouillon", valeur: brouillon, ton: brouillon > 0 ? "info" as const : "muted" as const, testId: "pastille-brouillon", data: { nombre: brouillon } },
  ];
  return (
    <div className="flex flex-col gap-10">
      <EnTete icon={Link2} titre="Liens Coolify" pastilles={pastilles} testId="entete-liens"
        actions={suivi.data?.derniere_pr ? <a className="btn btn-primary btn-xs gap-1" href={suivi.data.derniere_pr} target="_blank" rel="noreferrer" data-testid="ouvrir-pr"><ExternalLink size={13} /> Ouvrir la PR</a> : undefined}>
        <p className="text-base-content/70">Chaque stack déployable doit avoir une entrée <code>.coolify.yaml</code> qui la relie à sa ressource Coolify. L'état est comparé à Coolify en <strong>lecture seule</strong> ; vos corrections sont ajoutées à un brouillon, jamais écrites directement dans cloud-infra.</p>
        {Object.keys(equipes).length > 0 && (
          <div className="flex flex-wrap items-center gap-2 text-xs" data-testid="equipes-chargement" aria-live="polite">
            <span className="text-base-content/60">Équipes Coolify :</span>
            {Object.entries(equipes).map(([t, e]) => (
              <span key={t} className={`badge badge-sm gap-1 ${e === "erreur" ? "badge-error badge-soft" : e === "ok" && !illisibles[t] ? "badge-success badge-soft" : e === "ok" ? "badge-warning badge-soft" : "badge-ghost"}`} data-testid="equipe-etat" data-equipe={t} data-etat={e === "ok" && illisibles[t] ? "illisible" : e}>
                {e === "en_cours" && <span className="loading loading-spinner loading-xs" />}{equipeLabel(t)}
              </span>
            ))}
          </div>
        )}
      </EnTete>
      {Object.entries(illisibles).map(([t, m]) => (
        <div key={t} role="note" className="alert alert-soft text-sm" data-testid="equipe-illisible"><CloudOff size={16} /> Équipe Coolify « {equipeLabel(t)} » illisible : {m}. Seuls les contrôles locaux ont été faits pour ses stacks.</div>
      ))}
      {Object.entries(erreurs).map(([t, m]) => (
        <div key={t} role="alert" className="alert alert-error alert-soft text-sm" data-testid="equipe-erreur"><TriangleAlert size={16} /> Lecture de l'équipe « {equipeLabel(t)} » impossible : {m}</div>
      ))}
      {err && <div role="alert" className="alert alert-error text-sm">{err}</div>}
      {info && <div role="status" className="alert alert-success alert-soft text-sm flex justify-between" data-testid="ajoute">{info}<button className="btn btn-ghost btn-xs" onClick={() => setInfo(undefined)} aria-label="Fermer">Fermer</button></div>}
      <div className="space-y-4 mb-2" role="toolbar" aria-label="Filtres">
        <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
          <div className="flex flex-wrap gap-2">
            {([["tous", "Toutes"], ["a_corriger", "À corriger"], ["lies", "Liées"]] as [Filter, string][]).map(([id, l]) => (
              <button key={id} className={`btn btn-sm ${filter === id ? "btn-active btn-primary" : ""}`} aria-pressed={filter === id} onClick={() => setFilter(id)}>{l} <span className="opacity-60">{count(id)}</span></button>
            ))}
          </div>
          <label className="input input-sm input-bordered flex items-center gap-2 w-full sm:w-72"><Search size={14} /><input type="search" aria-label="Rechercher" placeholder="Rechercher une stack" value={text} onChange={(e) => setText(e.target.value)} /></label>
          {me.role === "operator" && aLier.length > 0 && (
            <div className="sm:ml-auto flex items-center gap-3" data-testid="lier-file">
              <span className="text-xs text-base-content/60 hidden lg:inline">Un assistant enchaîne les stacks une par une.</span>
              <button className="btn btn-primary btn-sm" onClick={() => lier(aLier)} data-testid="lier-manquantes"><ListChecks size={14} /> Lier les stacks à corriger <span className="badge badge-sm">{aLier.length}</span></button>
            </div>
          )}
        </div>
      </div>
      {shown.length === 0 && <EtatVide icon={SearchX} titre="Aucune stack ne correspond">Modifiez le filtre ou la recherche.</EtatVide>}
      {servers.map((srv) => {
        const groupes = groupesDe(shown.filter((s) => s.serveur === srv));
        return (
          <section key={srv} className="space-y-5" data-testid={`liens-${srv}`}>
            <h2 className="font-semibold flex items-center gap-2 text-lg">{srv} <span className="ui-pastille" data-ton="primary">{groupes.length} stack{groupes.length > 1 ? "s" : ""}</span></h2>
            <div className="grid grid-cols-1 gap-6 sm:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4">
              {groupes.map((g) => <CarteGroupe key={g.nom} g={g} onOpen={() => setOuvert(`${srv}\u0000${g.nom}`)} />)}
            </div>
          </section>
        );
      })}
      {tiroir && (
        <Tiroir key={ouvert} titre={tiroir.nom} sousTitre={<span className="font-mono">{srvOuvert}</span>} testId="tiroir-lien" onFermer={() => setOuvert(undefined)}
          icone={<StackIcon stack={tiroir.nom} server={srvOuvert} size={26} />}>
          {tiroir.stacks.map((s) => <Card key={s.stack} s={s} canEdit={me.role === "operator"} busy={busy === s.stack} onDraft={(a) => draft(s.stack, a)} onLier={() => lier([s, ...aLier.filter((x) => x.stack !== s.stack)])} />)}
        </Tiroir>
      )}
      {suivi.data && <BarreBrouillon titre="Liens Coolify" nombre={suivi.data.total} vers="/liens-coolify/valider" />}
    </div>
  );
}
