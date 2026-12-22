// WASI preview1 imports used by the bundled stdin/stdout reactors only.
// Command modules and the general-purpose SDK keep the full WASI host.
const empty = new Uint8Array(0);
const badFileDescriptor = 8;
function join(parts) {
  if (!parts.length) return empty;
  if (parts.length === 1) return parts[0];
  const bytes = new Uint8Array(parts.reduce((size, part) => size + part.length, 0));
  let at = 0;
  for (const part of parts) {
    bytes.set(part, at);
    at += part.length;
  }
  return bytes;
}

export class ReactorIO {
  #memory;
  #input;
  #index;
  #offset;
  #out = [];
  #err = [];

  initialize(instance) {
    this.#memory = instance.exports.memory;
    instance.exports._initialize?.();
  }
  attach(input) {
    this.#input = Array.isArray(input) ? input : [input];
    this.#offset = this.#index = 0;
  }
  detach() {
    this.#input = undefined;
    this.#out.length = this.#err.length = 0;
  }
  get stdout() { return join(this.#out); }
  get stderr() { return join(this.#err); }

  // Reacquire the buffer on every import. WASM may have grown its memory
  // since the previous call, including while waiting for a font.
  wasiImport = {
    environ_sizes_get: (count, size) => {
      const view = new DataView(this.#memory.buffer);
      view.setUint32(count, 0, true);
      view.setUint32(size, 0, true);
      return 0;
    },
    environ_get: () => 0,
    sched_yield: () => 0,
    proc_exit: code => { throw new Error("PressJet reactor exited with code " + code); },
    clock_time_get: (clock, precision, ptr) => {
      if (clock !== 0 && clock !== 1) return 28; // EINVAL
      const ns = clock === 0 ? BigInt(Date.now()) * 1000000n : BigInt(Math.round(performance.now() * 1e6));
      new DataView(this.#memory.buffer).setBigUint64(ptr, ns, true);
      return 0;
    },
    random_get: (ptr, size) => {
      const bytes = new Uint8Array(this.#memory.buffer, ptr, size);
      for (let i = 0; i < size; i += 65536) crypto.getRandomValues(bytes.subarray(i, i + 65536));
      return 0;
    },
    fd_read: (fd, vectors, count, result) => {
      if (fd !== 0 || !this.#input) return badFileDescriptor;
      const mem = new DataView(this.#memory.buffer);
      let total = 0;
      for (let i = 0; i < count; i++, vectors += 8) {
        const dst = new Uint8Array(mem.buffer, mem.getUint32(vectors, true), mem.getUint32(vectors + 4, true));
        let pos = 0;
        while (pos < dst.length && this.#index < this.#input.length) {
          const src = this.#input[this.#index];
          const n = Math.min(dst.length - pos, src.length - this.#offset);
          dst.set(n === src.length ? src : src.subarray(this.#offset, this.#offset + n), pos);
          pos += n;
          this.#offset += n;
          if (this.#offset === src.length) {
            this.#index++;
            this.#offset = 0;
          }
        }
        total += pos;
        if (pos < dst.length) break;
      }
      mem.setUint32(result, total, true);
      return 0;
    },
    fd_write: (fd, vectors, count, result) => {
      if (fd !== 1 && fd !== 2) return badFileDescriptor;
      const mem = new DataView(this.#memory.buffer);
      const parts = fd === 1 ? this.#out : this.#err;
      let total = 0;
      for (let i = 0; i < count; i++, vectors += 8) {
        const src = new Uint8Array(mem.buffer, mem.getUint32(vectors, true), mem.getUint32(vectors + 4, true));
        // The guest can reuse this span immediately after returning.
        if (src.length) parts.push(src.slice());
        total += src.length;
      }
      mem.setUint32(result, total, true);
      return 0;
    },
  };
}
