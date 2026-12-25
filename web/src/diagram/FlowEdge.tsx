import { BaseEdge, EdgeLabelRenderer, type EdgeProps, getSmoothStepPath } from "@xyflow/react";
import type { EdgeData } from "./layout";
import { roundedPath } from "./route";

/**
 * Lien orthogonal qui contourne les cartes. Les liens d'un même faisceau (même source ou même cible) ne dessinent que
 * leurs tronçons propres : le tronc commun n'est tracé qu'une fois. Mis en avant, un lien redessine sa route complète.
 */
export function FlowEdge(props: EdgeProps) {
  const { sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition } = props;
  const data = props.data as (EdgeData & { full?: boolean; dim?: boolean }) | undefined;
  let path: string, lx: number, ly: number;
  if (data?.route) {
    const runs = data.full || !data.runs ? [data.route] : data.runs;
    path = runs.map((r) => roundedPath(r)).join(" ");
    lx = data.labelPos?.x ?? 0; ly = data.labelPos?.y ?? 0;
  } else {
    const [p, x, y] = getSmoothStepPath({ sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition, borderRadius: 8 });
    path = p; lx = x + (data?.labelShift?.dx ?? 0); ly = y + (data?.labelShift?.dy ?? 0);
  }
  const showAll = !data?.route || data.full || !data.runs;
  const markerEnd = showAll || data?.arrowEnd ? props.markerEnd : undefined;
  const markerStart = showAll || data?.arrowStart ? props.markerStart : undefined;
  const color = String(props.style?.stroke ?? "#888");
  return (
    <>
      <BaseEdge id={props.id} path={path} markerEnd={markerEnd} markerStart={markerStart} style={props.style} interactionWidth={props.interactionWidth}
        label={props.label} labelX={lx} labelY={ly} labelStyle={props.labelStyle} labelShowBg={props.labelShowBg}
        labelBgStyle={props.labelBgStyle} labelBgPadding={props.labelBgPadding} labelBgBorderRadius={props.labelBgBorderRadius} />
      {data?.trunk && (
        <EdgeLabelRenderer>
          <div className="edge-trunk nodrag nopan" data-trunk={data.trunk.n}
            style={{ position: "absolute", transform: `translate(-50%, -50%) translate(${data.trunk.pos.x}px, ${data.trunk.pos.y}px)`, background: color, opacity: data.dim ? 0 : 1,
              color: "#fff", fontSize: 10, fontWeight: 600, padding: "2px 6px", borderRadius: 9, pointerEvents: "none", zIndex: 1200, whiteSpace: "nowrap", transition: "opacity .2s" }}>
            {data.trunk.text}
          </div>
        </EdgeLabelRenderer>
      )}
    </>
  );
}

export const edgeTypes = { flow: FlowEdge };
