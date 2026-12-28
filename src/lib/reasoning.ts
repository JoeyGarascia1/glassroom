import type { ModelInfo, Reasoning } from "../types";

/** The thinking settings a model lets you choose, besides its own default. Empty when there is
 *  nothing to choose, as with a model that always thinks. */
export function reasoningChoices(model: ModelInfo | undefined): Reasoning[] {
  const offered = model?.reasoning_options ?? [];
  const has = (option: string) => offered.includes(option);
  if (offered.length < 2) return [];
  const choices: Reasoning[] = [];
  if (has("off")) choices.push("off");
  if (has("low")) choices.push("low");
  if (has("medium")) choices.push("medium");
  // Models with a plain switch have "on" instead of levels
  if (has("high") || has("on")) choices.push("high");
  return choices;
}

export function reasoningLabel(model: ModelInfo | undefined, choice: Reasoning | null): string {
  if (choice === null) {
    // It can be more than "high", so "auto" alone would hide the slowest setting
    const usual = model?.reasoning_default;
    return usual ? `auto (${usual === "xhigh" ? "very high" : usual})` : "auto";
  }
  return choice === "high" && !model?.reasoning_options.includes("high") ? "on" : choice;
}
