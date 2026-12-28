// unpacks replay batches in the version 1 layout from FRONTEND_CONTRACT.md
import type { Frame, PersonState, VehicleKind } from "./lco-engine.ts";

const STATES: PersonState[] = [
  "at_origin", "waiting", "boarding", "traveling", "transferring", "unloading", "accepted", "unresolved",
];
const KINDS: VehicleKind[] = ["household", "fleet", "background"];

/** decodes what replay_batch returns and throws on anything malformed */
export function decodeReplay(data: ArrayBuffer): Frame[] {
  const b = new Uint8Array(data);
  const view = new DataView(data);
  if (b.length < 12 || String.fromCharCode(...b.subarray(0, 4)) !== "LCOR") throw new Error("not a replay batch");
  if (view.getUint16(4, true) !== 1) throw new Error(`unsupported replay version ${view.getUint16(4, true)}`);
  let at = 12;
  const byte = () => {
    if (at >= b.length) throw new Error("replay batch ends early");
    return b[at++];
  };
  const num = () => {
    let v = 0;
    for (let k = 0, x = 128; x >= 128; k++) {
      if (k === 5) throw new Error("replay number too long");
      x = byte();
      v += (x & 127) * 2 ** (7 * k);
    }
    return v;
  };
  const list = (each: (id: number) => void) => {
    let id = 0;
    for (let n = num(); n > 0; n--) each((id += num()));
  };

  const vehicles = new Map<number, [number, number]>();
  const roads = new Map<number, [number, number]>();
  let closed: number[] = [];
  const out: Frame[] = [];

  const sorted = (m: Map<number, [number, number]>) => [...m].sort((x, y) => x[0] - y[0]);
  for (let n = view.getUint32(8, true); n > 0; n--) {
    if (at + 4 > b.length) throw new Error("replay batch ends early");
    const end = at + 4 + view.getUint32(at, true);
    at += 4;
    const delta = byte() === 1;
    if (!delta) {
      vehicles.clear();
      roads.clear();
    } else if (out.length === 0) throw new Error("batch starts with a delta");

    const index = num(), tick = num(), tickMs = num();
    const people = Object.fromEntries(STATES.map((s) => [s, num()])) as Frame["people"];
    if (delta) list((id) => void vehicles.delete(id));
    list((id) => void vehicles.set(id, [num(), num()]));
    list((id) => {
      const count = num(), fill = num();
      if (count > 0) roads.set(id, [count, fill]);
      else roads.delete(id);
    });
    if (byte() === 1) {
      closed = [];
      list((id) => void closed.push(id));
    }
    if (at !== end) throw new Error("replay frame has the wrong length");
    out.push({
      index,
      tick,
      t_s: (tick * tickMs) / 1000,
      people,
      vehicles: sorted(vehicles).map(([id, [rk, dm]]) => ({
        id, kind: KINDS[rk % 4], road: Math.floor(rk / 4), offset_m: dm / 10,
      })),
      roads: sorted(roads).map(([road, [count, fill]]) => ({ road, vehicles: count, fill_permille: fill })),
      closed_roads: closed,
    });
  }
  if (at !== b.length) throw new Error("trailing bytes after replay batch");
  return out;
}
