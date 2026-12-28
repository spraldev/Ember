# Tauri v2 host for the engine

Shows how an application embeds `lco-engine`. There is no user interface; `dist/` is a placeholder for the frontend build.

`src/commands.rs` has three commands. `install()` in `src/lib.rs` adds them and one shared `Engine`.

```ts
import { Channel, invoke } from "@tauri-apps/api/core";
import type { LcoOperations, RunEvent, RunId } from "../../bindings/lco-engine";

// Any operation from FRONTEND_CONTRACT.md. Rejects with an EngineError object.
const call = <K extends keyof LcoOperations>(name: K, request: LcoOperations[K]["request"]) =>
  invoke<LcoOperations[K]["response"]>("lco_call", { name, request });

// Progress of one run, until it ends.
function subscribe(run: RunId, onEvent: (e: RunEvent) => void) {
  const channel = new Channel<RunEvent>();
  channel.onmessage = onEvent;
  return invoke("lco_subscribe", { run, channel });
}

// Replay frames as bytes; decode them with bindings/replay.ts.
const frames = (run: RunId, from: number, count: number) =>
  invoke<ArrayBuffer>("lco_replay_batch", { request: { run, from, count } });
```

Cancel with `call("cancel_run", { run })`; the `cancelled` event confirms it.

```sh
cargo test     # drives the commands through Tauri's IPC on its mock runtime, without a window
```

This crate is its own workspace, so building the engine never pulls in Tauri. Requests may name files to read and directories to write. Give the commands only to windows whose content you control.
