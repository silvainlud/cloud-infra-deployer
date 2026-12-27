import { Background, Controls, type Edge, MiniMap, type Node, type NodeTypes, ReactFlow, ReactFlowProvider } from "@xyflow/react";
import { useTheme } from "../theme";

/** Canevas React Flow commun (même fond, contrôles et mini-carte que le diagramme réseau, thème clair/sombre). */
export default function FlowCanvas({ nodes, edges, nodeTypes, onNodeClick, onPaneClick, minimap = true, height = 480, fitKey }: {
  nodes: Node[]; edges: Edge[]; nodeTypes: NodeTypes; onNodeClick?: (id: string) => void; onPaneClick?: () => void; minimap?: boolean; height?: number;
  /** Change quand la forme du graphe change (étape ajoutée en direct) : le canevas se recadre. */
  fitKey?: string | number;
}) {
  const theme = useTheme();
  return (
    <ReactFlowProvider>
      <div style={{ height }} className="rounded-box border border-base-300 bg-base-100 overflow-hidden" data-testid="flow">
        <ReactFlow key={fitKey} nodes={nodes} edges={edges} nodeTypes={nodeTypes} fitView fitViewOptions={{ padding: 0.15, maxZoom: 1 }} minZoom={0.2} maxZoom={1.6}
          nodesDraggable={false} nodesConnectable={false} elementsSelectable
          proOptions={{ hideAttribution: true }}
          onNodeClick={(_, n) => onNodeClick?.(n.id)} onPaneClick={onPaneClick}>
          <Background /><Controls showInteractive={false} />
          {minimap && <MiniMap pannable zoomable style={{ background: "var(--color-base-100)" }} maskColor={theme.effective === "dark" ? "rgba(2,6,23,0.55)" : "rgba(100,116,139,0.15)"} />}
        </ReactFlow>
      </div>
    </ReactFlowProvider>
  );
}
