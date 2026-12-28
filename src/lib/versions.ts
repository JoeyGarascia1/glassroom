import type { ModelInfo, TestCase, TestRun } from "../types";

/** Whether another version of the model gave this answer, one with other weights under the same
 *  name. False if that can't be told. */
export function isEarlier(run: TestRun, models: ModelInfo[]): boolean {
  const now = models.find((m) => m.id === run.model_id)?.weights;
  return !!now && !!run.weights && run.weights !== now;
}

/** The tests with only the answers of the models as they are now. */
export const withoutEarlier = (cases: TestCase[], models: ModelInfo[]): TestCase[] =>
  cases.map((c) => ({ ...c, runs: c.runs.filter((r) => !isEarlier(r, models)) }));
