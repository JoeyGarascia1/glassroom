/** A readable name for a model that isn't in the list any more. */
export function shortModelName(modelId: string): string {
  return modelId
    .replace(/^.*\//, "") // publisher prefix, as in qwen/qwen3-32b
    .replace(/-mlx$|-4bit$|-fp8$/i, "")
    .replace(/-/g, " ")
    .replace(/\b\w/g, (c) => c.toUpperCase());
}

const known = new Map<string, string>();
let readFrom: unknown;

/** The name of a model. LM Studio's list is empty while it is closed, so names it gave earlier
 *  stay. `unknown` is for one it never named. */
export function modelName(
  models: { id: string; display_name: string }[],
  id: string,
  unknown = shortModelName(id)
): string {
  if (models !== readFrom) {
    readFrom = models;
    for (const m of models) known.set(m.id, m.display_name);
  }
  return known.get(id) ?? unknown;
}
