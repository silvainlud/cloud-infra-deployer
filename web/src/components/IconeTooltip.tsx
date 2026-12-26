import type { LucideIcon } from "lucide-react";

const TONES = { ok: "text-success", warn: "text-warning", bad: "text-error", info: "text-info", accent: "text-secondary", muted: "text-base-content/50" } as const;

const SENS = { top: "tooltip-top", bottom: "tooltip-bottom", left: "tooltip-left", right: "tooltip-right" } as const;

/** Petit indicateur : une icône lucide sobre, le libellé complet et l'explication dans une info-bulle (daisyUI), accessible (aria-label + title). */
export default function IconeTooltip({ icon: Icon, label, detail, tone = "muted", size = 16, testId, data, sens = "top" }: {
  icon: LucideIcon; label: string; detail?: string; tone?: keyof typeof TONES; size?: number; testId?: string; data?: Record<string, string>; sens?: "top" | "bottom" | "left" | "right";
}) {
  const text = detail ? `${label} — ${detail}` : label;
  const attrs = Object.fromEntries(Object.entries(data ?? {}).map(([k, v]) => [`data-${k}`, v]));
  return (
    <span className={`tooltip ${SENS[sens]} inline-flex`} data-tip={text} title={text} data-testid={testId} {...attrs}>
      <span role="img" aria-label={text} className={`inline-flex items-center ${TONES[tone]}`}><Icon size={size} /></span>
    </span>
  );
}
