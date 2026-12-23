// A small zip file, its files stored as they are (nothing here is worth packing): the eDots add-on for Chrome.
const TABLE = Uint32Array.from({ length: 256 }, (_, n) => { for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1; return n; });
const crc32 = (bytes) => { let c = -1; for (const b of bytes) c = TABLE[(c ^ b) & 255] ^ (c >>> 8); return ~c >>> 0; };

/** files: {name: Uint8Array} -> the bytes of the zip. */
export function zip(files) {
  const parts = [], index = [];
  let at = 0;
  const put = (list, fields, ...rest) => {
    const head = new DataView(new ArrayBuffer(fields.reduce((n, [size]) => n + size, 0)));
    let o = 0;
    for (const [size, value] of fields) { if (size === 2) head.setUint16(o, value, true); else head.setUint32(o, value, true); o += size; }
    const all = [new Uint8Array(head.buffer), ...rest];
    list.push(...all);
    return all.reduce((n, p) => n + p.length, 0);
  };
  for (const [name, body] of Object.entries(files)) {
    // needs 2.0, names in UTF-8, stored, 1 January 2026, checksum, sizes, length of the name, no extra
    const path = new TextEncoder().encode(name), about = [[2, 20], [2, 0x800], [2, 0], [2, 0], [2, 0x5c21], [4, crc32(body)], [4, body.length], [4, body.length], [2, path.length], [2, 0]];
    put(index, [[4, 0x02014b50], [2, 20], ...about, [2, 0], [2, 0], [2, 0], [4, 0], [4, at]], path);
    at += put(parts, [[4, 0x04034b50], ...about], path, body);
  }
  const size = index.reduce((n, p) => n + p.length, 0), count = Object.keys(files).length;
  put(index, [[4, 0x06054b50], [2, 0], [2, 0], [2, count], [2, count], [4, size], [4, at], [2, 0]]);
  const all = [...parts, ...index], out = new Uint8Array(all.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of all) { out.set(p, o); o += p.length; }
  return out;
}
