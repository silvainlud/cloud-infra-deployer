// Bouton « retour » commun des pages secondaires : placé AU-DESSUS du hero (PageHero), à distance fixe de lui.
// Usage : <EnteteAvecRetour retour={{ vers: "/liens-coolify", libelle: "Liens Coolify" }}><PageHero … /></EnteteAvecRetour>
import { ArrowLeft } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router-dom";

export interface CibleRetour { libelle: string; vers?: string; onClick?: () => void }

export function BoutonRetour({ libelle, vers, onClick }: CibleRetour) {
  const classe = "btn btn-ghost btn-sm gap-1.5 -ml-2 w-fit";
  return vers
    ? <Link to={vers} className={classe} data-testid="bouton-retour"><ArrowLeft size={15} aria-hidden /> {libelle}</Link>
    : <button type="button" className={classe} onClick={onClick} data-testid="bouton-retour"><ArrowLeft size={15} aria-hidden /> {libelle}</button>;
}

/** Bouton retour puis hero, groupés : l'écart avec le reste de la page reste celui des sections. */
export default function EnteteAvecRetour({ retour, children }: { retour: CibleRetour; children: ReactNode }) {
  return <div className="flex flex-col gap-3"><BoutonRetour {...retour} />{children}</div>;
}
