/** A readable name for a model that isn't in the list any more. */
export function shortModelName(modelId: string): string {
  return modelId
    .replace(/^.*\//, "") // publisher prefix, as in qwen/qwen3-32b
    .replace(/-mlx$|-4bit$|-fp8$/i, "")
    .replace(/-/g, " ")
    .replace(/\b\w/g, (c) => c.toUpperCase());
}
