import { BaseEdge, type EdgeProps, getSmoothStepPath } from "@xyflow/react";
import type { EdgeData } from "./layout";
import { roundedPath } from "./route";

/** Lien orthogonal qui contourne les cartes ; la pastille de port glisse le long du tracé pour ne recouvrir aucune autre. */
export function FlowEdge(props: EdgeProps) {
  const { sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition } = props;
  const data = props.data as EdgeData | undefined;
  let path: string, lx: number, ly: number;
  if (data?.route && data.labelPos) {
    path = roundedPath(data.route);
    lx = data.labelPos.x; ly = data.labelPos.y;
  } else {
    const [p, x, y] = getSmoothStepPath({ sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition, borderRadius: 8 });
    path = p; lx = x + (data?.labelShift?.dx ?? 0); ly = y + (data?.labelShift?.dy ?? 0);
  }
  return (
    <BaseEdge id={props.id} path={path} markerEnd={props.markerEnd} markerStart={props.markerStart} style={props.style} interactionWidth={props.interactionWidth}
      label={props.label} labelX={lx} labelY={ly} labelStyle={props.labelStyle} labelShowBg={props.labelShowBg}
      labelBgStyle={props.labelBgStyle} labelBgPadding={props.labelBgPadding} labelBgBorderRadius={props.labelBgBorderRadius} />
  );
}

export const edgeTypes = { flow: FlowEdge };
