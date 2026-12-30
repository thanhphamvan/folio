import { Aes256Gcm, CipherSuite, DhkemP256HkdfSha256, HkdfSha256 } from '@hpke/core'

export const MAKE_KEY = 'ssh-keygen -t ecdsa -b 256 -m PKCS8 -f folio-key'

const EC = { name: 'ECDH', namedCurve: 'P-256' }
const POINT = 65
const PBKDF2 = '2a864886f70d01050c'
const HASHES = { '2a864886f70d0207': 'SHA-1', '2a864886f70d0209': 'SHA-256', '2a864886f70d020a': 'SHA-384', '2a864886f70d020b': 'SHA-512' }
const AES_BITS = { '608648016503040102': 128, '60864801650304012a': 256 }
const SEQUENCE = 0x30
const PUBLIC_POINT = 0xa1

const suite = new CipherSuite({ kem: new DhkemP256HkdfSha256(), kdf: new HkdfSha256(), aead: new Aes256Gcm() })
const utf8 = (text) => new TextEncoder().encode(text)
const hex = (buffer) => [...new Uint8Array(buffer)].map((byte) => byte.toString(16).padStart(2, '0')).join('')
const base64url = (bytes) => btoa(String.fromCharCode(...bytes)).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')

function der(bytes) {
  const items = []
  for (let at = 0; at < bytes.length; ) {
    const tag = bytes[at++]
    let size = bytes[at++]
    if (size > 127) {
      let count = size & 127
      for (size = 0; count > 0; count--) size = size * 256 + bytes[at++]
    }
    items.push({ tag, body: bytes.subarray(at, (at += size)) })
  }
  return items
}

async function decryptKey(file, passphrase) {
  const [scheme, data] = der(der(file)[0].body)
  const [kdf, cipher] = der(der(scheme.body)[1].body)
  const [kdfName, kdfOptions] = der(kdf.body)
  const [salt, rounds, ...rest] = der(kdfOptions.body)
  const prf = rest.find((item) => item.tag === SEQUENCE)
  const hash = prf ? HASHES[hex(der(prf.body)[0].body)] : 'SHA-1'
  const [cipherName, iv] = der(cipher.body)
  const length = AES_BITS[hex(cipherName.body)]
  if (hex(kdfName.body) !== PBKDF2 || !hash || !length) throw new Error('unknown key encryption')
  const secret = await crypto.subtle.importKey('raw', utf8(passphrase), 'PBKDF2', false, ['deriveKey'])
  const options = { name: 'PBKDF2', hash, salt: salt.body, iterations: parseInt(hex(rounds.body), 16) }
  const key = await crypto.subtle.deriveKey(options, secret, { name: 'AES-CBC', length }, false, ['decrypt'])
  return new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-CBC', iv: iv.body }, key, data.body))
}

// ssh-keygen on macOS spells the whole curve out and drops leading zeros of the
// secret number. Browsers refuse such a file, so the numbers are read here.
async function importPair(file) {
  const [, secret, ...rest] = der(der(der(der(file)[0].body)[2].body)[0].body)
  const point = der(rest.find((item) => item.tag === PUBLIC_POINT).body)[0].body.slice(1)
  const d = new Uint8Array(32)
  d.set(secret.body, d.length - secret.body.length)
  const jwk = { kty: 'EC', crv: EC.namedCurve, d: base64url(d), x: base64url(point.subarray(1, 33)), y: base64url(point.subarray(33)) }
  return {
    privateKey: await crypto.subtle.importKey('jwk', jwk, EC, false, ['deriveBits']),
    publicKey: await crypto.subtle.importKey('raw', point, EC, true, []),
  }
}

export async function unlock(pem, passphrase) {
  const found = /-----BEGIN ENCRYPTED PRIVATE KEY-----([^-]+)-----END/.exec(pem)
  if (!found) throw new Error(`This file is not a private key that folio can read, or it has no passphrase. Make one with: ${MAKE_KEY}`)
  try {
    const file = Uint8Array.from(atob(found[1]), (char) => char.charCodeAt(0))
    return await importPair(await decryptKey(file, passphrase))
  } catch {
    throw new Error('The passphrase is wrong, or this is not an ECDSA key of 256 bits.')
  }
}

export async function connect(keys, token) {
  const psk = { id: utf8('folio token'), key: utf8(token) }
  const point = await crypto.subtle.exportKey('raw', keys.publicKey)
  const mac = await crypto.subtle.importKey('raw', psk.key, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign'])
  const proof = await crypto.subtle.sign('HMAC', mac, point)
  const hello = await fetch('/api/key', { method: 'POST', headers: { 'X-Key': hex(point), 'X-Proof': hex(proof) } })
  if (!hello.ok) throw new Error(`folio refused the key (${await hello.text()}). Open the link that folio printed last.`)
  const id = hello.headers.get('X-Id')
  const server = await suite.kem.deserializePublicKey(await hello.arrayBuffer())

  return async (method, url, { version = '', body = '' } = {}) => {
    const plain = await new Blob([`${method} ${url}\n${version}\n`, body]).arrayBuffer()
    const asked = await suite.seal({ recipientPublicKey: server, info: utf8('folio request'), psk }, plain, utf8(id))
    const response = await fetch('/api/sealed', { method: 'POST', headers: { 'X-Id': id }, body: new Blob([asked.enc, asked.ct]) })
    if (!response.ok) throw new Error(`folio refused the message: ${await response.text()}`)
    const sealed = await response.arrayBuffer()
    const answer = { recipientKey: keys, enc: sealed.slice(0, POINT), info: utf8('folio reply'), psk }
    const bytes = new Uint8Array(await suite.open(answer, sealed.slice(POINT), asked.enc))
    let at = 0
    const line = () => {
      const start = at
      at = bytes.indexOf(10, start) + 1
      return new TextDecoder().decode(bytes.subarray(start, at - 1))
    }
    const [status, kind, found] = [line(), line(), line()]
    return new Response(bytes.subarray(at), { status: Number(status), headers: { 'Content-Type': kind, 'X-Version': found } })
  }
}
