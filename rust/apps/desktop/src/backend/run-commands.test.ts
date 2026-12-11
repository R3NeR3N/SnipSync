import { describe, expect, it } from "vitest";
import { runCommands } from "./run-commands";

describe("設定の欄のコマンド", () => {
  it("「部品の保存先」（Python 版の CUDA の部品の置き場）は、Rust 版には無い", () => {
    expect("openGpuFolder" in runCommands).toBe(false);
  });
});
