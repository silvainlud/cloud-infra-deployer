import { Background, Controls, MiniMap, ReactFlow, type Edge } from "@xyflow/react";
import { useMemo, useState } from "react";
import { api } from "../api";
import { buildGraph } from "../components/layout";
import { useAsync } from "../hooks";
import type { Flow, Via } from "../types";

const LEGEND: { via: Via; label: string; color: string }[] = [
  { via: "public", label: "Public (Traefik)", color: "#f59e0b" },
  { via: "tailnet", label: "Tailnet (Headscale)", color: "#16a34a" },
  { via: "local", label: "Réseau Docker local", color: "#64748b" },
];

export default function DiagramPage() {
  const view = useAsync(api.diagram, []);
  const [hidden, setHidden] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<Edge | null>(null);
  const graph = useMemo(() => (view.data ? buildGraph(view.data, hidden) : null), [view.data, hidden]);

  if (view.error) return <div role="alert" className="alert alert-error">{view.error.message}</div>;
  if (!graph || !view.data) return <span className="loading loading-spinner" />;
  const flows = (selected?.data?.flows ?? []) as Flow[];
  const toggle = (v: string) => setHidden((h) => { const n = new Set(h); n.has(v) ? n.delete(v) : n.add(v); return n; });

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-4">
        <h1 className="text-2xl font-semibold">Diagramme réseau</h1>
        {LEGEND.map((l) => (
          <label key={l.via} className="label cursor-pointer gap-2">
            <input type="checkbox" className="checkbox checkbox-sm" checked={!hidden.has(l.via)} onChange={() => toggle(l.via)} />
            <span className="inline-block w-5 h-0.5" style={{ background: l.color }} />{l.label}
          </label>
        ))}
        <span className="text-sm text-base-content/60">Pointillés : à confirmer · contour rouge/orange : constat de cohérence{view.data.findings_run ? ` (${view.data.findings_run})` : ""}</span>
      </div>
      <div className="grid gap-4 lg:grid-cols-[1fr_20rem]">
        <div className="h-[70vh] bg-base-100 border border-base-300 rounded-box overflow-hidden" data-testid="diagram">
          <ReactFlow nodes={graph.nodes} edges={graph.edges} fitView minZoom={0.1} nodesConnectable={false} onEdgeClick={(_, e) => setSelected(e)} onPaneClick={() => setSelected(null)}>
            <Background /><Controls showInteractive={false} /><MiniMap pannable zoomable />
          </ReactFlow>
        </div>
        <aside className="bg-base-100 border border-base-300 rounded-box p-4 space-y-3 overflow-y-auto max-h-[70vh]">
          <h2 className="font-semibold">{selected ? `${selected.source} → ${selected.target}` : "Flux"}</h2>
          {!selected && <p className="text-sm text-base-content/60">Cliquez sur un lien pour voir les flux, leurs ports et leur usage.</p>}
          {flows.map((f, i) => (
            <div key={i} className="text-sm border-l-4 pl-2" style={{ borderColor: LEGEND.find((l) => l.via === f.via)?.color }}>
              <div className="font-mono text-xs">{f.de} → {f.vers}</div>
              <div>{f.usage}</div>
              <div className="text-base-content/60">ports {f.ports.join(", ")}{f.ports_internes.length ? ` · internes ${f.ports_internes.join(", ")}` : ""}{f.a_confirmer ? " · à confirmer" : ""}</div>
            </div>
          ))}
        </aside>
      </div>
    </div>
  );
}
