// 背景の仕事（保存のあとのタイムラインの書き直し）の数（Python 版 gui/runner.py の JobQueue.busy）。
// 一括処理の状態は state/run.ts の runStore。書き直しの間も、処理を始めない・閉じるときに聞く（Python 版と同じ）。
import { createStore, useStore } from "./store";

export interface JobsState {
  /** 頼んだまま終わっていない書き直しの数。 */
  rewriting: number;
}

export const jobsStore = createStore<JobsState>({ rewriting: 0 });

export function useJobs<S>(selector: (s: JobsState) => S): S {
  return useStore(jobsStore, selector);
}
