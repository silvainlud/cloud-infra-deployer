// Page de liaison des stacks à leur ressource Coolify (pleine page) : /liens-coolify/lier?stack=data2/immich&stack=… (la file est dans l'adresse).
// L'assistant enchaîne les stacks ; une fois terminé (ou sur Échap) on revient à Liens Coolify.
import { Link2 } from "lucide-react";
import { useMemo } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { api } from "../api";
import AssistantLiaison from "../components/AssistantLiaison";
import EnteteAvecRetour from "../components/BoutonRetour";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { Me } from "../types";

export default function LierStacks({ me }: { me: Me }) {
  const nav = useNavigate();
  const [sp] = useSearchParams();
  const demandees = useMemo(() => sp.getAll("stack"), [sp]);
  const local = useAsync(api.conformiteLocal, []);
  const retour = (info?: string) => nav("/liens-coolify", { state: info ? { info } : undefined });
  if (local.loading && !local.data) return <div className="space-y-3" aria-busy="true" data-testid="chargement-liaison"><div className="skeleton h-10 w-full" /><div className="skeleton h-40 w-full" /></div>;
  if (!local.data) return <div role="alert" className="alert alert-error">{local.error?.message ?? "Chargement impossible"}</div>;
  const file = demandees.map((n) => local.data!.stacks.find((s) => s.stack === n)).filter((s): s is NonNullable<typeof s> => !!s);
  if (me.role !== "operator") return <div role="note" className="alert alert-soft text-sm">Le droit d'opération est requis pour lier des stacks. <button className="btn btn-sm" onClick={() => retour()}>Retour à Liens Coolify</button></div>;
  if (file.length === 0) return <div role="note" className="alert text-sm" data-testid="liaison-vide">Aucune stack à lier. <button className="btn btn-sm" onClick={() => retour()}>Retour à Liens Coolify</button></div>;
  return (
    <div className="flex flex-col gap-8">
    <EnteteAvecRetour retour={{ libelle: "Liens Coolify", onClick: () => retour() }}>
      <PageHero icon={Link2} titre="Lier des stacks" sousTitre="Reliez chaque stack à sa ressource Coolify ; l'assistant enchaîne les stacks." />
    </EnteteAvecRetour>
    <AssistantLiaison file={file} equipes={local.data.toutes_equipes}
      onAdd={async (stack, r) => { await api.conformiteBrouillon(stack, "ajouter", r); }}
      onClose={(ajoutees) => retour(ajoutees ? `${ajoutees} stack${ajoutees > 1 ? "s" : ""} ajoutée${ajoutees > 1 ? "s" : ""} au brouillon.` : undefined)} />
    </div>
  );
}
