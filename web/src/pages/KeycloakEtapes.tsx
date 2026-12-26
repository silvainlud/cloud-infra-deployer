// Barre d'étapes des assistants Keycloak : pastille ronde avec icône, étapes faites cochées en vert, étape en cours mise en valeur (aria-current).
import { Check, type LucideIcon } from "lucide-react";

export default function KeycloakEtapes({ etapes, courante, libelle, terminee = false }: { etapes: readonly { label: string; icone: LucideIcon }[]; courante: number; libelle: string; terminee?: boolean }) {
  return (
    <ol className="keycloak-etapes" aria-label={libelle} data-testid="keycloak-etapes">
      {etapes.map((e, i) => {
        const etat = terminee || i < courante ? "fait" : i === courante ? "en-cours" : "a-venir";
        const Icone = e.icone;
        return (
          <li key={e.label} className="keycloak-etape" data-etat={etat} aria-current={i === courante && !terminee ? "step" : undefined}>
            <span className="keycloak-etape-pastille" aria-hidden>{etat === "fait" ? <Check size={16} /> : <Icone size={16} />}</span>
            <span className="keycloak-etape-libelle">{e.label}</span>
          </li>
        );
      })}
    </ol>
  );
}
