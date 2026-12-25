import { BaseEdge, type EdgeProps, getSmoothStepPath } from "@xyflow/react";
import type { EdgeData } from "./layout";

/** Lien orthogonal dont la pastille de port peut glisser le long du tracé pour ne recouvrir aucune autre. */
export function FlowEdge(props: EdgeProps) {
  const { sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition, data } = props;
  const [path, lx, ly] = getSmoothStepPath({ sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition, borderRadius: 8 });
  const sh = (data as EdgeData | undefined)?.labelShift ?? { dx: 0, dy: 0 };
  return (
    <BaseEdge id={props.id} path={path} markerEnd={props.markerEnd} markerStart={props.markerStart} style={props.style} interactionWidth={props.interactionWidth}
      label={props.label} labelX={lx + sh.dx} labelY={ly + sh.dy} labelStyle={props.labelStyle} labelShowBg={props.labelShowBg}
      labelBgStyle={props.labelBgStyle} labelBgPadding={props.labelBgPadding} labelBgBorderRadius={props.labelBgBorderRadius} />
  );
}

export const edgeTypes = { flow: FlowEdge };
