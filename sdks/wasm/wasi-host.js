import { File, OpenFile, WASI } from "@bjorn3/browser_wasi_shim";

// The general SDK also accepts command modules and older WASI guests.
export class WasiHost extends WASI {
  constructor() { super([], [], []); }
  attach(input, mode, instance) {
    const output = new File([]);
    const errors = new File([]);
    const stdin = new OpenFile(new File([]));
    const stdout = new OpenFile(output);
    const files = [stdin, stdout, new OpenFile(errors)];
    // Requests are immutable while the reactor runs. The WASI shim copies
    // each returned span into linear memory, so don't copy it twice.
    const spans = Array.isArray(input) ? input : [input];
    let span = 0, offset = 0;
    stdin.fd_read = size => {
      while (span + 1 < spans.length && offset === spans[span].length) {
        span++;
        offset = 0;
      }
      const data = spans[span].subarray(offset, offset + size);
      offset += data.length;
      return { ret: 0, data };
    };
    // The shim gives us an owned slice for each write. Most PDF replies
    // arrive in one write. Retain that slice and let OpenFile append tails.
    stdout.fd_write = data => {
      if (!output.data.length && data.buffer !== instance.exports.memory.buffer) {
        output.data = data;
        stdout.file_pos = BigInt(data.length);
        return { ret: 0, nwritten: data.length };
      }
      return OpenFile.prototype.fd_write.call(stdout, data);
    };
    this.fds = files;
    this.args = ["pressjet", mode];
  }
  get stdout() { return this.fds[1].file.data; }
  get stderr() { return this.fds[2].file.data; }
  detach() { this.fds = []; }
}
