import { Background, Controls, MiniMap, ReactFlow, ReactFlowProvider } from "@xyflow/react";
import { useCallback, useMemo, useState } from "react";
import { api } from "../api";
import { buildLayout } from "../diagram/layout";
import { buildModel, type Level, VIA_COLOR, VIA_LABEL } from "../diagram/model";
import { nodeTypes } from "../diagram/nodes";
import { useAsync } from "../hooks";
import type { DiagramView, Via } from "../types";

const LEVELS: { id: Level; label: string }[] = [
  { id: "servers", label: "Serveurs" }, { id: "stacks", label: "Stacks" }, { id: "containers", label: "Conteneurs" },
];

function DiagramCanvas({ view }: { view: DiagramView }) {
  const model = useMemo(() => buildModel(view), [view]);
  const [level, setLevel] = useState<Level>("stacks");
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [hiddenVia, setHiddenVia] = useState<Set<Via>>(new Set());
  const layout = useMemo(() => buildLayout(model, { level, expanded, hiddenVia }), [model, level, expanded, hiddenVia]);
  const toggleVia = useCallback((v: Via) => setHiddenVia((h) => { const n = new Set(h); if (!n.delete(v)) n.add(v); return n; }), []);
  const toggleStack = useCallback((id: string) => setExpanded((e) => { const n = new Set(e); if (!n.delete(id)) n.add(id); return n; }), []);

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-4">
        <h1 className="text-2xl font-semibold">Diagramme réseau</h1>
        <div className="join">
          {LEVELS.map((l) => (
            <button key={l.id} className={`btn btn-sm join-item ${level === l.id ? "btn-primary" : ""}`} onClick={() => setLevel(l.id)}>{l.label}</button>
          ))}
        </div>
        {(Object.keys(VIA_COLOR) as Via[]).map((v) => (
          <label key={v} className="label cursor-pointer gap-2">
            <input type="checkbox" className="checkbox checkbox-sm" checked={!hiddenVia.has(v)} onChange={() => toggleVia(v)} />
            <span className="inline-block w-5 h-0.5" style={{ background: VIA_COLOR[v] }} />{VIA_LABEL[v]}
          </label>
        ))}
      </div>
      <div className="h-[calc(100vh-11rem)] min-h-[480px] bg-base-100 border border-base-300 rounded-box overflow-hidden" data-testid="diagram">
        <ReactFlow
          key={level} nodes={layout.nodes} edges={layout.edges} nodeTypes={nodeTypes} fitView minZoom={0.05} maxZoom={2}
          nodesConnectable={false} elementsSelectable={false} zoomOnDoubleClick={false}
          onNodeDoubleClick={(_, n) => { if (n.type === "stack" || n.type === "stackGroup") toggleStack(n.id); }}
        >
          <Background /><Controls showInteractive={false} /><MiniMap pannable zoomable />
        </ReactFlow>
      </div>
    </div>
  );
}

export default function DiagramPage() {
  const view = useAsync(api.diagram, []);
  if (view.error && !view.data) return <div role="alert" className="alert alert-error">{view.error.message}</div>;
  if (!view.data) return <span className="loading loading-spinner" />;
  return <ReactFlowProvider><DiagramCanvas view={view.data} /></ReactFlowProvider>;
}
