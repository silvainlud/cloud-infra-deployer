/** Diff unifié coloré (sortie de `unified_diff` côté service). */
export default function DiffView({ diff, testId = "diff" }: { diff: string; testId?: string }) {
  return (
    <pre className="text-xs bg-base-200 rounded-box p-2 overflow-x-auto" data-testid={testId}>
      {diff.split("\n").map((l, i) => {
        const cls = l.startsWith("+++") || l.startsWith("---") ? "text-base-content/60" : l.startsWith("+") ? "text-success" : l.startsWith("-") ? "text-error" : l.startsWith("@@") ? "text-info" : "";
        return <div key={i} className={cls}>{l || " "}</div>;
      })}
    </pre>
  );
}

/** Diff ligne à ligne de deux petits textes (plus longue sous-suite commune) : sert à montrer « avant → après » d'un fichier de liaison. */
export function lineDiff(before: string | null, after: string): string {
  const a = before === null ? [] : before.replace(/\n$/, "").split("\n");
  const b = after.replace(/\n$/, "").split("\n");
  const m = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) m[i][j] = a[i] === b[j] ? m[i + 1][j + 1] + 1 : Math.max(m[i + 1][j], m[i][j + 1]);
  const out: string[] = [];
  let i = 0, j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) { out.push(" " + a[i]); i++; j++; }
    else if (j < b.length && (i >= a.length || m[i][j + 1] >= m[i + 1][j])) { out.push("+" + b[j]); j++; }
    else { out.push("-" + a[i]); i++; }
  }
  return out.join("\n");
}
