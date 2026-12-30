// Pictogramme d'avertissement orange avec une infobulle personnalisée (survol ou focus clavier), à la place de lignes de texte.
import { TriangleAlert } from "lucide-react";

export default function Avertissements({ messages, titre = "Avertissement", testId }: { messages: string[]; titre?: string; testId?: string }) {
  const liste = messages.filter(Boolean);
  if (!liste.length) return null;
  return (
    <span className="relative group inline-flex align-middle" data-testid={testId}>
      <button type="button" className="inline-flex items-center gap-0.5 rounded-full p-1 text-warning hover:bg-warning/15 focus-visible:bg-warning/15 outline-none" aria-label={`${titre} : ${liste.join(" ; ")}`}>
        <TriangleAlert size={16} />
        {liste.length > 1 && <span className="text-[10px] font-semibold leading-none">{liste.length}</span>}
      </button>
      <span role="tooltip" className="pointer-events-none invisible opacity-0 group-hover:visible group-hover:opacity-100 group-focus-within:visible group-focus-within:opacity-100 transition-opacity absolute left-1/2 top-full z-30 mt-1.5 w-72 max-w-[80vw] -translate-x-1/2 rounded-box border border-warning/40 bg-base-100 p-3 text-left shadow-lg">
        <span className="mb-1.5 flex items-center gap-1.5 text-xs font-semibold text-warning"><TriangleAlert size={13} />{titre}{liste.length > 1 ? "s" : ""}</span>
        <span className="block space-y-1.5">
          {liste.map((m) => <span key={m} className="block text-xs font-normal text-base-content/80 leading-snug">{m}</span>)}
        </span>
      </span>
    </span>
  );
}
