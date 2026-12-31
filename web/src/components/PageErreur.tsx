// Pages d'erreur : 404, accès refusé, erreur serveur, API injoignable, erreur d'affichage. Message clair, action utile,
// détail technique replié (jamais affiché brut par défaut).
import { ArrowLeft, FileQuestion, Home, LogIn, LockKeyhole, RefreshCw, ServerCrash, ShieldAlert, WifiOff, Bug, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { ApiError } from "../api";
import Logo from "./Logo";
import { PageHero } from "./PageHero";

export type GenreErreur = "introuvable" | "refuse" | "serveur" | "reseau" | "session" | "affichage";

const GENRES: Record<GenreErreur, { code: string; icone: LucideIcon; titre: string; message: string }> = {
  introuvable: { code: "404", icone: FileQuestion, titre: "Page introuvable", message: "Cette adresse ne correspond à aucune page du Deployer. Elle a peut-être changé ou contient une faute de frappe." },
  refuse: { code: "403", icone: ShieldAlert, titre: "Accès refusé", message: "Votre compte n'a pas le droit d'ouvrir cette page ou d'effectuer cette action. Si cela vous semble anormal, vérifiez votre session ou vos droits Keycloak." },
  serveur: { code: "500", icone: ServerCrash, titre: "Le serveur a rencontré une erreur", message: "Le Deployer n'a pas pu traiter la demande. Réessayez dans un instant ; si le problème persiste, consultez le diagnostic." },
  reseau: { code: "···", icone: WifiOff, titre: "Deployer injoignable", message: "La connexion au serveur a échoué. Vérifiez que vous êtes bien connecté au VPN, puis réessayez." },
  session: { code: "401", icone: LockKeyhole, titre: "Connexion requise", message: "Votre session est absente ou a expiré. Reconnectez-vous avec votre compte Keycloak pour continuer ; la page sera rouverte ensuite." },
  affichage: { code: "···", icone: Bug, titre: "Cette page a rencontré une erreur", message: "L'affichage a planté. Vos données ne sont pas touchées : réessayez ou revenez au tableau de bord." },
};

/** Genre d'erreur selon l'exception reçue : statut HTTP d'une `ApiError` (0 : réseau), sinon erreur serveur. */
export function genreDe(e: unknown): GenreErreur {
  if (e instanceof ApiError) {
    if (e.status === 0 || e.status === 502 || e.status === 503 || e.status === 504) return "reseau";
    if (e.status === 401) return "session";
    if (e.status === 403) return "refuse";
    if (e.status === 404) return "introuvable";
  }
  return "serveur";
}

interface Props {
  genre: GenreErreur;
  /** Détail technique, replié par défaut. */
  detail?: string;
  onReessayer?: () => void;
  /** Hors du shell (pas de menu ni de routeur) : carte centrée au lieu du hero. */
  plein?: boolean;
  /** Sans en-tête : pour une page ou un bloc qui a déjà son propre hero. */
  compact?: boolean;
  testId?: string;
  /** Remplace le titre et le message du genre (ex. « Exécution introuvable »). */
  titre?: string;
  /** Code et icône propres à un cas particulier. */
  code?: string;
  icone?: LucideIcon;
  message?: string;
  /** Adresse de reconnexion (genre « session ») ; par défaut, la page courante. */
  lienConnexion?: string;
  children?: ReactNode;
}

export function PageErreur({ genre, detail, onReessayer, plein, compact, testId, titre, message, code, icone, lienConnexion, children }: Props) {
  const g = { ...GENRES[genre], ...(titre && { titre }), ...(message && { message }), ...(code && { code }), ...(icone && { icone }) };
  const Icone = g.icone;
  const actions = (
    <div className="flex flex-wrap justify-center gap-2">
      {genre === "session" && <a className="btn btn-primary btn-sm" href={lienConnexion ?? "/auth/login?next=" + encodeURIComponent(window.location.pathname + window.location.search)}><LogIn size={14} /> Se reconnecter</a>}
      {onReessayer && genre !== "session" && <button type="button" className="btn btn-primary btn-sm" onClick={onReessayer}><RefreshCw size={14} /> Réessayer</button>}
      {plein
        ? <a className="btn btn-sm" href="/"><Home size={14} /> Tableau de bord</a>
        : <><button type="button" className="btn btn-sm" onClick={() => window.history.back()}><ArrowLeft size={14} /> Retour</button>
            <Link className="btn btn-sm" to="/"><Home size={14} /> Tableau de bord</Link></>}
      {children}
    </div>
  );
  const corps = (
    <div className="ui-erreur-page flex flex-col items-center gap-3 px-6 py-10 text-center" data-genre={genre} data-testid={testId ?? "page-erreur"} role="alert">
      <div className="ui-erreur-code" aria-hidden>{g.code}</div>
      <div className="ui-erreur-icone grid place-items-center size-14 rounded-full" aria-hidden><Icone size={28} strokeWidth={1.75} /></div>
      <h2 className="text-lg font-semibold">{g.titre}</h2>
      <p className="text-sm text-base-content/70 max-w-prose">{g.message}</p>
      {actions}
      {detail && (
        <details className="text-xs text-base-content/60 max-w-prose w-full">
          <summary className="cursor-pointer select-none">Détails techniques</summary>
          <p className="font-mono mt-2 break-words text-left rounded-lg bg-base-200 border border-base-300 p-3">{detail}</p>
        </details>
      )}
    </div>
  );
  if (plein)
    return (
      <div className="min-h-screen grid place-items-center bg-base-200 p-6">
        <div className="w-full max-w-lg flex flex-col items-center gap-4">
          <div className="flex items-center gap-2"><Logo size={32} /><span className="font-semibold">Deployer</span></div>
          <div className="w-full">{corps}</div>
        </div>
      </div>
    );
  if (compact) return corps;
  return (
    <div className="space-y-6">
      <PageHero icon={Icone} titre={g.titre} sousTitre="Quelque chose s'est mal passé" />
      {corps}
    </div>
  );
}

/** Échec de chargement d'une ressource (`useAsync`) : carte d'erreur adaptée au statut, avec « Réessayer ». */
export function ErreurChargement({ erreur, reload }: { erreur: Error; reload?: () => void }) {
  return <PageErreur compact genre={genreDe(erreur)} detail={erreur.message} onReessayer={reload} testId="erreur-chargement" />;
}
