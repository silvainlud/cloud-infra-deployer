// Pictogramme d'avertissement orange avec une infobulle personnalisée (survol ou focus clavier), à la place de lignes de texte.
import { TriangleAlert, type LucideIcon } from "lucide-react";

type Couleur = "warning" | "neutre" | "info" | "success" | "error";
const TONS: Record<Couleur, { texte: string; fond: string; bord: string }> = {
  warning: { texte: "text-warning", fond: "hover:bg-warning/15 focus-visible:bg-warning/15", bord: "border-warning/40" },
  neutre: { texte: "text-base-content/55", fond: "hover:bg-base-200 focus-visible:bg-base-200", bord: "border-base-300" },
  info: { texte: "text-info", fond: "hover:bg-info/15 focus-visible:bg-info/15", bord: "border-info/40" },
  success: { texte: "text-success", fond: "hover:bg-success/15 focus-visible:bg-success/15", bord: "border-success/40" },
  error: { texte: "text-error", fond: "hover:bg-error/15 focus-visible:bg-error/15", bord: "border-error/40" },
};

export default function Avertissements({ messages, titre = "Avertissement", testId, icon: Icon = TriangleAlert, ton: couleur = "warning", aligne = "centre" }: { messages: string[]; titre?: string; testId?: string; icon?: LucideIcon; ton?: Couleur; aligne?: "centre" | "droite" }) {
  const ton = TONS[couleur];
  const liste = messages.filter(Boolean);
  if (!liste.length) return null;
  return (
    <span className="relative group inline-flex align-middle" data-testid={testId}>
      <button type="button" className={`inline-flex items-center gap-0.5 rounded-full p-1 ${ton.texte} ${ton.fond} outline-none`} aria-label={`${titre} : ${liste.join(" ; ")}`}>
        <Icon size={16} />
        {liste.length > 1 && <span className="text-[10px] font-semibold leading-none">{liste.length}</span>}
      </button>
      <span role="tooltip" className={`pointer-events-none invisible opacity-0 group-hover:visible group-hover:opacity-100 group-focus-within:visible group-focus-within:opacity-100 transition-opacity absolute top-full z-30 mt-1.5 w-72 max-w-[80vw] ${aligne === "droite" ? "right-0" : "left-1/2 -translate-x-1/2"} rounded-box border ${ton.bord} bg-base-100 p-3 text-left shadow-lg`}>
        <span className={`mb-1.5 flex items-center gap-1.5 text-xs font-semibold ${ton.texte}`}><Icon size={13} />{titre}{liste.length > 1 ? "s" : ""}</span>
        <span className="block space-y-1.5">
          {liste.map((m) => <span key={m} className="block text-xs font-normal text-base-content/80 leading-snug">{m}</span>)}
        </span>
      </span>
    </span>
  );
}
