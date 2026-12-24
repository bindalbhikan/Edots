// Locks a value here in the browser so that only GitHub can open it: libsodium's sealed box, which GitHub asks for. A one-time
// key pair, nonce = BLAKE2b of both public keys, XSalsa20-Poly1305; the answer is the one-time public key and the box.
import { hsalsa, xsalsa20poly1305 } from '@noble/ciphers/salsa.js';
import { blake2b } from '@noble/hashes/blake2.js';

const words = (bytes: Uint8Array) => { const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength); return Uint32Array.from({ length: bytes.length / 4 }, (_, i) => v.getUint32(i * 4, true)); };
const bytesOf = (from: Uint32Array) => { const out = new Uint8Array(from.length * 4), v = new DataView(out.buffer); from.forEach((w, i) => v.setUint32(i * 4, w, true)); return out; };
const SIGMA = words(new TextEncoder().encode('expand 32-byte k'));

export async function seal(text: string, key: string): Promise<string> {
  const to = Uint8Array.from(atob(key), (c) => c.charCodeAt(0));
  if (to.length !== 32) throw new Error('GitHub gave no usable key. Reload the page and try again.');
  let once: Uint8Array, shared: Uint8Array;
  try {
    const pair = await crypto.subtle.generateKey({ name: 'X25519' }, false, ['deriveBits']) as CryptoKeyPair;
    once = new Uint8Array(await crypto.subtle.exportKey('raw', pair.publicKey));
    shared = new Uint8Array(await crypto.subtle.deriveBits({ name: 'X25519', public: await crypto.subtle.importKey('raw', to, { name: 'X25519' }, false, []) }, pair.privateKey, 256));
  } catch { throw new Error('This browser is too old to lock the value. Update it, or use a newer one.'); }
  const box = new Uint32Array(8), both = new Uint8Array(64);
  hsalsa(SIGMA, words(shared), new Uint32Array(4), box);
  both.set(once); both.set(to, 32);
  const locked = xsalsa20poly1305(bytesOf(box), blake2b(both, { dkLen: 24 })).encrypt(new TextEncoder().encode(text));
  return btoa(String.fromCharCode(...once, ...locked));
}
