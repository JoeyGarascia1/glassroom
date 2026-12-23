import type { AppConfig, ModelInfo } from "../types";

const GIB = 1024 ** 3;
const round1 = (n: number) => Math.round(n * 10) / 10;

/** Context length a model gets when nobody picks one: the profile default, capped by the model. */
export function defaultContext(model: ModelInfo, config: AppConfig | null): number {
  const profile = config?.profiles[config.active_profile];
  return Math.min(profile?.default_context_length ?? 8192, model.max_context_length);
}

/** Weights plus the memory of every chat that can run at once. The same formula as the backend
 *  guardrail (`kv_cache_gb`), so a "Fits" badge and the actual load decision agree. */
export function neededGb(model: ModelInfo, contextLength: number): number {
  const job = model.kv_bytes_per_token * contextLength + model.kv_fixed_bytes;
  const once = model.read_bytes_per_token * contextLength + model.work_bytes;
  const jobs = Math.max(model.parallel_jobs, 1);
  const pile = model.pile_bytes_per_token * contextLength * jobs * (jobs + 1);
  return round1(model.size_gb + round1((job * jobs + pile + once) / GIB));
}
