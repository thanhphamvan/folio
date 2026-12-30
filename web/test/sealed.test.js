import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createHash, createHmac, generateKeyPairSync } from 'node:crypto'
import { Aes256Gcm, CipherSuite, DhkemP256HkdfSha256, HkdfSha256 } from '@hpke/core'
import { connect, unlock } from '../src/sealed.js'

const PASSPHRASE = 'mật khẩu'
const wrap = (body) => `-----BEGIN ENCRYPTED PRIVATE KEY-----\n${body}\n-----END ENCRYPTED PRIVATE KEY-----\n`
const make = (options = {}, cipher = 'aes-256-cbc') =>
  generateKeyPairSync('ec', {
    namedCurve: 'P-256',
    ...options,
    privateKeyEncoding: { type: 'pkcs8', format: 'pem', cipher, passphrase: PASSPHRASE },
    publicKeyEncoding: { type: 'spki', format: 'jwk' },
  })
const xOf = async (keys) => (await crypto.subtle.exportKey('jwk', keys.publicKey)).x

// A throwaway key from ssh-keygen on macOS whose secret number is one byte short.
const SHORT = `MIHeMEkGCSqGSIb3DQEFDTA8MBsGCSqGSIb3DQEFDDAOBAgPZ/rjlhU03AICCAAw
HQYJYIZIAWUDBAECBBAF0ZzCSVQmYurx1hUniDggBIGQGPDTPjm0qCfpoHLtti6v
TvX3iyTPiyAjVis7FWeuF73SIr0XBfu2TzYYgn/6gv6wFUgn9MwurKcbxKrcd7/l
Nxi4HqJqGr3Z627ZlBXlPnCEhYQ4FjzCxgsW+HmNCIWm5tf0QC/gpUFAl21nr14I
yJQGLTio2wHj7Va90gUdd+8Mw90xlrr+KSLkLOgZLwyq`

test('unlock reads the keys that ssh-keygen and openssl write', async () => {
  for (const { privateKey, publicKey } of [make(), make({ paramEncoding: 'explicit' }, 'aes-128-cbc')]) {
    const keys = await unlock(privateKey, PASSPHRASE)
    assert.equal(await xOf(keys), publicKey.x)
    assert.equal(keys.privateKey.extractable, false)
  }
  assert.equal(await xOf(await unlock(wrap(SHORT), PASSPHRASE)), '1Mt55gNifkMy0ljvIVyWUW15m4ulnkf6i4duIicndCM')
})

test('unlock says what is wrong with a key', async () => {
  await assert.rejects(unlock(make().privateKey, 'wrong'), /passphrase is wrong/)
  await assert.rejects(unlock(make({ namedCurve: 'P-384' }).privateKey, PASSPHRASE), /256 bits/)
  await assert.rejects(unlock(wrap('AAAA'), PASSPHRASE), /passphrase is wrong/)
  await assert.rejects(unlock('-----BEGIN OPENSSH PRIVATE KEY-----\nb3Bl\n-----END', PASSPHRASE), /ssh-keygen/)
})

test('a message shows only the id, and a changed or swapped answer is refused', async (t) => {
  const suite = new CipherSuite({ kem: new DhkemP256HkdfSha256(), kdf: new HkdfSha256(), aead: new Aes256Gcm() })
  const utf8 = (text) => new TextEncoder().encode(text)
  const token = 'ab'.repeat(32)
  const psk = { id: utf8('folio token'), key: utf8(token) }
  const server = await suite.kem.generateKeyPair()
  const wire = []
  let client = null
  let meddle = (bytes) => bytes
  t.mock.method(globalThis, 'fetch', async (url, { headers, body }) => {
    if (url === '/api/key') {
      const point = Buffer.from(headers['X-Key'], 'hex')
      assert.equal(headers['X-Proof'], createHmac('sha256', token).update(point).digest('hex'))
      client = await suite.kem.deserializePublicKey(point)
      const id = createHash('sha256').update(point).digest('hex')
      return new Response(await suite.kem.serializePublicKey(server.publicKey), { headers: { 'X-Id': id } })
    }
    const sent = new Uint8Array(await body.arrayBuffer())
    wire.push(url + JSON.stringify(headers) + Buffer.from(sent).toString('latin1'))
    const enc = sent.slice(0, 65)
    const asked = { recipientKey: server, enc, info: utf8('folio request'), psk }
    const plain = Buffer.from(await suite.open(asked, sent.slice(65), utf8(headers['X-Id']))).toString()
    const reply = await suite.seal({ recipientPublicKey: client, info: utf8('folio reply'), psk }, utf8(`409\ntext/plain\n7-1\n${plain}`), enc)
    return new Response(meddle(new Uint8Array(await new Blob([reply.enc, reply.ct]).arrayBuffer())))
  })

  const send = await connect(await unlock(make().privateKey, PASSPHRASE), token)
  const answer = await send('PUT', 'file?path=secret.md', { version: '5-1', body: 'line one\nline two' })
  assert.equal(answer.status, 409)
  assert.equal(answer.headers.get('X-Version'), '7-1')
  assert.equal(await answer.text(), 'PUT file?path=secret.md\n5-1\nline one\nline two')
  for (const word of ['secret.md', 'line one', '5-1', token]) assert.ok(!wire[0].includes(word), word)

  let first = null
  meddle = (bytes) => (first = bytes)
  await send('GET', 'files')
  meddle = () => first
  await assert.rejects(send('GET', 'files'))
  meddle = (bytes) => bytes.with(-1, bytes.at(-1) ^ 1)
  await assert.rejects(send('GET', 'files'))
})
