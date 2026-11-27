import type { SituationalDialogueFraming } from "../../../types/project";

export function resolveDialogueFraming(
  values: SituationalDialogueFraming[] = [], layout: string, nodeId: string, asset: string | undefined
) {
  const frames = values.filter(value => value.layout === layout);
  return frames.find(value => !value.isDefault && value.nodeId === nodeId)
    ?? frames.find(value => value.isDefault && value.nodeId === nodeId)
    ?? frames.find(value => !value.nodeId && !value.isDefault && value.asset === asset)
    ?? frames.find(value => value.isDefault);
}
