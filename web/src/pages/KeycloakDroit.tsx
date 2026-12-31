// Droit Keycloak « aucun » : dit quoi faire, avec les noms réels lus de la configuration et les groupes que le deployer a lus dans le jeton
// de l'utilisateur connecté (noms de groupes seulement). Aucun secret, aucune autre donnée personnelle.
import { ShieldAlert } from "lucide-react";
import type { DiagnosticDroit } from "../keycloakApi";

export default function DroitAucun({ d }: { d?: DiagnosticDroit }) {
  // Modèle des droits par périmètre : pas de groupes deployer-keycloak ; l'ancien texte n'est servi que par le modèle historique (le serveur
  // ne fournit `diagnostic_droit` que dans ce modèle).
  if (!d) return (
    <div role="status" className="alerte-ambre text-sm items-start" data-testid="droit-aucun">
      <ShieldAlert size={16} className="mt-0.5" />
      <div className="space-y-1.5 flex-1 min-w-0">
        <p className="font-medium">Il vous manque la permission keycloak.read sur au moins un périmètre</p>
        <p>Demandez un groupe <code>Deployer | …</code> qui la porte, puis reconnectez-vous. Vos droits actuels : Diagnostic &gt; Mes droits.</p>
      </div>
    </div>
  );
  const op = d?.groupes_operateur.join(" ou ") || "deployer-keycloak";
  const ad = d?.groupes_admin.join(" ou ") || "deployer-keycloak-admin";
  const claim = d?.claim ?? "groups";
  const realm = d?.realm_connexion ?? "de connexion";
  const lus = d?.groupes_lus ?? [];
  return (
    <div role="status" className="alerte-ambre text-sm items-start" data-testid="droit-aucun">
      <ShieldAlert size={16} className="mt-0.5" />
      <div className="space-y-1.5 flex-1 min-w-0">
        <p className="font-medium">Aucun droit Keycloak pour votre compte</p>
        <p>Ajoutez votre utilisateur au groupe <code>{op}</code> (opérateur) ou <code>{ad}</code> (administrateur) du realm <code>{realm}</code>, vérifiez que le mapper « Group Membership » (claim <code>{claim}</code>, Add to ID token) est dans le jeton, puis reconnectez-vous. Le rôle <code>deployer-admins</code> ne suffit pas : les droits Keycloak sont séparés.</p>
        <p className="text-xs" data-testid="groupes-lus">Valeurs lues dans la claim <code>{claim}</code> de votre jeton : {lus.length ? lus.map((g) => <code key={g} className="mr-1">{g}</code>) : <strong>aucune (mapper absent, ou claim d'un autre nom que « {claim} »)</strong>}</p>
      </div>
    </div>
  );
}
