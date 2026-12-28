import type { AppConfig, ModelInfo, ShopModelItem } from "../types";

const GIB = 1024 ** 3;
/** What MLX leaves behind while it writes, in full contexts */
const OLD_COPIES = 2.5;
const round1 = (n: number) => Math.round(n * 10) / 10;

/** Context length a model gets when nobody picks one: its per-role override if assigned to
 *  main/bulk, otherwise the profile default, capped by the model's maximum. */
export function defaultContext(model: ModelInfo, config: AppConfig | null): number {
  const roleCtx = [config?.main_model?.now, config?.bulk_model?.now]
    .filter((r): r is NonNullable<typeof r> => Boolean(r && r.model === model.id && r.context_length && r.context_length >= 1024))
    .reduce<number>((max, r) => Math.max(max, r.context_length ?? 0), 0);
  const profile = config?.profiles[config.active_profile];
  const wanted = roleCtx > 0 ? roleCtx : (profile?.default_context_length ?? 8192);
  return Math.min(wanted, model.max_context_length);
}

/** Weights plus the memory of every chat that can run at once. The same formula as the backend
 *  guardrail (`kv_cache_gb`), so a "Fits" badge and the actual load decision agree. */
export function neededGb(model: ModelInfo, contextLength: number): number {
  const job = model.kv_bytes_per_token * contextLength + model.kv_fixed_bytes;
  const once = model.read_bytes_per_token * contextLength + model.work_bytes;
  const jobs = Math.max(model.parallel_jobs, 1);
  const pile = model.pile_bytes_per_token * contextLength * jobs * (jobs + 1);
  const copies = model.format.toLowerCase() === "mlx" ? OLD_COPIES : 0;
  const old = copies * model.kv_bytes_per_token * contextLength;
  return round1(model.size_gb + round1((job * jobs + pile + old + once) / GIB));
}

/** How a model of the shop would fit here, chats included: now, once memory is free, with a smaller
 *  setting, or not at all. */
export function shopFit(item: ShopModelItem, freeGb: number, budgetGb: number): { kind: "fits" | "warn" | "blocked"; label: string; why: string } {
  const need = `${item.size_is_exact ? "" : "~"}${item.needed_gb.toFixed(1)} GB`;
  const why = "What it needs with its chats, as set in Settings";
  if (item.needed_gb <= freeGb) return { kind: "fits", label: `Fits · needs ${need}`, why };
  if (item.needed_gb <= budgetGb) return { kind: "warn", label: `Free memory first · needs ${need}`, why };
  if (item.fits_with) return { kind: "warn", label: `Too large as set · needs ${need}`, why: `With its chats, ${item.fits_with}` };
  return { kind: "blocked", label: `Too large · needs ${need}`, why };
}
