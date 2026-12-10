// 小さな状態の入れ物。状態は、変えずに作り直す（不変）。React の部品は useStore で必要な部分だけを読む。
import { useSyncExternalStore } from "react";

export interface Store<T> {
  get(): T;
  /** 状態を作り直す。fn は、前の状態から新しい状態を返す（同じものを返せば、何も知らせない）。 */
  update(fn: (s: T) => T): void;
  subscribe(listener: () => void): () => void;
}

export function createStore<T>(initial: T): Store<T> {
  let state = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => state,
    update(fn) {
      const next = fn(state);
      if (next === state) return;
      state = next;
      for (const l of listeners) l();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

/** selector は、状態の一部を、そのまま返す（新しい物を作ると、毎回「変わった」になる）。 */
export function useStore<T, S>(store: Store<T>, selector: (s: T) => S): S {
  return useSyncExternalStore(store.subscribe, () => selector(store.get()));
}
