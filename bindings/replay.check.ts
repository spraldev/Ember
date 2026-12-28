// checks the ts decoder against frames the rust one wrote
// scripts/check-bindings.sh runs this
import { deepStrictEqual, throws } from "node:assert";
import { readFileSync } from "node:fs";
import { decodeReplay } from "./replay.ts";

const at = (name: string) => readFileSync(new URL(`../mocks/${name}`, import.meta.url));
const bin = new Uint8Array(at("replay.bin"));
const frames = decodeReplay(bin.buffer.slice(bin.byteOffset, bin.byteOffset + bin.byteLength) as ArrayBuffer);
deepStrictEqual(frames, JSON.parse(at("replay.json").toString()));

for (const cut of [3, 11, 20, bin.length - 1]) {
  throws(() => decodeReplay(bin.slice(0, cut).buffer as ArrayBuffer));
}
console.log(`replay decoder: ${frames.length} frames agree`);
