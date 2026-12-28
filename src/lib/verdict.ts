import type { TestCase } from "../types";

/** How many of the jobs on which two models differ the better one has to win, so that two equally
 *  good ones get there by chance in at most 1 of 20 sets. Null when there are too few jobs. */
export function winsNeeded(jobs: number): number | null {
  let ways = 1;
  let atLeast = 0;
  let needed: number | null = null;
  for (let wins = jobs; wins > jobs / 2; wins--) {
    atLeast += ways;
    if (atLeast / 2 ** jobs > 0.025) break;
    needed = wins;
    ways = (ways * wins) / (jobs - wins + 1);
  }
  return needed;
}

/** What the marks of the test set say about a model and another one: the first of `others` that has
 *  judged answers, or else the one with the most. Null without anything to compare. */
export function verdict(
  cases: TestCase[],
  model: string,
  others: (string | undefined)[],
  nameOf: (id: string) => string
): string | null {
  const judged = new Map<string, number>();
  for (const run of cases.flatMap((c) => c.runs)) {
    if (run.mark && run.model_id !== model) judged.set(run.model_id, (judged.get(run.model_id) ?? 0) + 1);
  }
  const most = [...judged].sort((a, b) => b[1] - a[1])[0]?.[0];
  const other = others.find((id) => id && judged.has(id)) ?? most;
  if (!other) return null;

  let [won, lost, same, unlike] = [0, 0, 0, 0];
  for (const { runs } of cases) {
    const [mine, theirs] = [model, other].map((id) => runs.find((r) => r.model_id === id && r.mark));
    if (!mine || !theirs) continue;
    if (mine.reasoning !== theirs.reasoning) unlike += 1;
    else if (mine.mark === theirs.mark) same += 1;
    else if (mine.mark === "right") won += 1;
    else lost += 1;
  }
  const [a, b] = [nameOf(model), nameOf(other)];
  if (won + lost + same === 0) {
    return unlike > 0
      ? `${a} and ${b} thought different amounts, so they can't be compared. Run both with the same choice.`
      : null;
  }
  const needed = winsNeeded(won + lost) ?? Infinity;
  const jobs = (wins: number, losses: number) => `${wins} ${wins === 1 ? "job" : "jobs"} to ${losses}`;
  const said =
    won >= needed
      ? `${a} is better than ${b}: ${jobs(won, lost)}`
      : lost >= needed
        ? `${b} is better than ${a}: ${jobs(lost, won)}`
        : `no clear winner yet between ${a} and ${b}: ${jobs(won, lost)}`;
  return `${said}${same > 0 ? `, and ${same} the same` : ""}.`;
}
