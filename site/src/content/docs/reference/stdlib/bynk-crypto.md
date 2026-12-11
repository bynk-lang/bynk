---
title: bynk.crypto
description: The API and the Bynk source of the first-party `bynk.crypto` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the adapter `bynk.crypto`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `Digest`

```bynk,ignore
type Digest = enum {
	Sha256,
	Sha384,
	Sha512,
}
```

A hash function for `Crypto.digest`, `Crypto.hmac` and `Crypto.verifyHmac`.
The set is what every platform's Web Crypto supports. It may gain
members in a minor release, so a `match` over it needs a wildcard.

### `Signature`

```bynk,ignore
type Signature = enum {
	Ed25519,
	EcdsaP256Sha256,
	RsaPkcs1Sha256,
}
```

A signature algorithm, fixed when a key is imported. `Ed25519` takes the
key formats Web Crypto does for it (PKCS#8 to sign, SPKI or 32 raw bytes
to verify); `EcdsaP256Sha256` is ECDSA over P-256 with SHA-256 and signs
and verifies the raw (IEEE P1363, `r || s`) form; `RsaPkcs1Sha256` is
RSASSA-PKCS1-v1_5 with SHA-256. It may gain members in a minor release,
so a `match` over it needs a wildcard.

### `CryptoError`

```bynk,ignore
type CryptoError = enum {
	InvalidKey(reason: String),
	UnsupportedAlgorithm(name: String),
	OpenFailed,
}
```

Why a key import failed. Neither variant carries key material: `reason`
and `name` describe the failure, never the bytes. `InvalidKey` is a key
the platform could not parse for the algorithm; `UnsupportedAlgorithm`
is an algorithm this platform's Web Crypto does not provide (an older
browser without Ed25519, say), named so the failure is never silent. It
may gain variants in a minor release, so a `match` over it needs a
wildcard.

### `SigningKey`

```bynk,ignore
type SigningKey = opaque Bytes
```

A key that signs, imported by `Crypto.importSigningKey`. It is opaque: its
bytes cannot be read back, and the platform holds it non-extractable. Like
a `Stream`, it lives for the call that imported it. It cannot be stored,
persisted, logged or sent, so it is refused in a `store`, a record or event
field, a handler parameter or result, and a wire type
(`bynk.types.key_at_boundary`), and it is not `Codable`, so `Json` and a
`Queue` refuse it. Import it again where it is needed.

### `VerifyKey`

```bynk,ignore
type VerifyKey = opaque Bytes
```

A key that verifies, imported by `Crypto.importVerifyKey` or
`Crypto.importVerifyJwk`. Opaque and unstorable exactly as `SigningKey` is.

### `CipherKey`

```bynk,ignore
type CipherKey = opaque Bytes
```

A key that encrypts and decrypts, imported by `Crypto.importCipherKey` or
`Crypto.importCipherKeyFromSecret`: AES-256-GCM, held non-extractable. Opaque
and unstorable exactly as `SigningKey` is.

### `Crypto`

```bynk,ignore
capability Crypto {
	fn digest(algorithm: Digest, data: Bytes) -> Effect[Bytes]
	fn hmac(algorithm: Digest, key: Bytes, data: Bytes) -> Effect[Bytes]
	fn verifyHmac(algorithm: Digest, key: Bytes, data: Bytes, mac: Bytes) -> Effect[Bool]
	fn equal(a: Bytes, b: Bytes) -> Effect[Bool]
	fn importSigningKey(algorithm: Signature, pkcs8: Bytes) -> Effect[Result[SigningKey, CryptoError]]
	fn importSigningKeyFromSecret(algorithm: Signature, secret: Secret) -> Effect[Result[SigningKey, CryptoError]]
	fn importVerifyKey(algorithm: Signature, key: Bytes) -> Effect[Result[VerifyKey, CryptoError]]
	fn importVerifyJwk(jwk: String) -> Effect[Result[VerifyKey, CryptoError]]
	fn importCipherKey(key: Bytes) -> Effect[Result[CipherKey, CryptoError]]
	fn importCipherKeyFromSecret(secret: Secret) -> Effect[Result[CipherKey, CryptoError]]
	fn seal(key: CipherKey, plaintext: Bytes, scope: Bytes) -> Effect[Bytes]
	fn open(key: CipherKey, sealed: Bytes, scope: Bytes) -> Effect[Result[Bytes, CryptoError]]
	fn deriveKey(secret: Bytes, salt: Bytes, info: Bytes, length: Int) -> Effect[Bytes]
	fn hashPassword(password: String) -> Effect[String]
	fn verifyPassword(password: String, stored: String) -> Effect[Bool]
	fn needsRehash(stored: String) -> Effect[Bool]
	fn sign(key: SigningKey, data: Bytes) -> Effect[Bytes]
	fn verify(key: VerifyKey, data: Bytes, signature: Bytes) -> Effect[Bool]
}
```

Cryptography over Web Crypto (`crypto.subtle`): digests, HMAC, constant-time
comparison, and signing and verification with imported keys. Every operation
is an `Effect` because `crypto.subtle` is asynchronous on every platform, so
there is no hashing in pure functions, refinements or invariants. Encodings
(`Bytes.toHex`, `Bytes.fromBase64`, …) stay pure.

No third-party crypto runs and nothing is polyfilled: a platform without
`crypto.subtle` (a browser outside a secure context) fails loudly.

Timing. `verifyHmac`, `verify` and `equal` do not return early on the first
differing byte, so they are the only way to compare a secret, a MAC, a
signature or a token's digest; `Bytes.compare` is not constant-time and must
never compare secrets. `digest`, `hmac` and `sign` run in time that does not
depend on the data in a way a program can exploit.

Keys and passwords. `deriveKey` is HKDF-SHA-256 (RFC 5869): `info` names what
the key is for, and `length` is 1 to 8160 bytes. `hashPassword` is salted
PBKDF2-HMAC-SHA-256 at a count Bynk chooses, returned as a self-describing
string; `verifyPassword` reads the parameters from it and compares in constant
time (a string not in the format is `false`); `needsRehash` says whether to
hash again after a successful login. The count is 600,000 on Node and in the
browser and 100,000 on Cloudflare Workers, which is the most Workers will run
and is below OWASP's guidance of 600,000 for this algorithm; a hash made off
Workers above 100,000 cannot be verified on Workers (`verifyPassword` is
`false`, with a logged warning). Cost: one `hashPassword` or `verifyPassword`
spends significant CPU, counted against a Worker's CPU limit: about 30 ms per
call at Workers' 100,000 iterations, so it needs the Workers Paid plan (the Free
plan allows 10 ms). There is no cheaper setting. Where that is not an option,
use an identity provider.

#### `Crypto.digest`

```bynk,ignore
fn digest(algorithm: Digest, data: Bytes) -> Effect[Bytes]
```

An operation of capability `Crypto`.

#### `Crypto.hmac`

```bynk,ignore
fn hmac(algorithm: Digest, key: Bytes, data: Bytes) -> Effect[Bytes]
```

An operation of capability `Crypto`.

#### `Crypto.verifyHmac`

```bynk,ignore
fn verifyHmac(algorithm: Digest, key: Bytes, data: Bytes, mac: Bytes) -> Effect[Bool]
```

An operation of capability `Crypto`.

#### `Crypto.equal`

```bynk,ignore
fn equal(a: Bytes, b: Bytes) -> Effect[Bool]
```

An operation of capability `Crypto`.

#### `Crypto.importSigningKey`

```bynk,ignore
fn importSigningKey(algorithm: Signature, pkcs8: Bytes) -> Effect[Result[SigningKey, CryptoError]]
```

An operation of capability `Crypto`.

#### `Crypto.importSigningKeyFromSecret`

```bynk,ignore
fn importSigningKeyFromSecret(algorithm: Signature, secret: Secret) -> Effect[Result[SigningKey, CryptoError]]
```

An operation of capability `Crypto`.

#### `Crypto.importVerifyKey`

```bynk,ignore
fn importVerifyKey(algorithm: Signature, key: Bytes) -> Effect[Result[VerifyKey, CryptoError]]
```

An operation of capability `Crypto`.

#### `Crypto.importVerifyJwk`

```bynk,ignore
fn importVerifyJwk(jwk: String) -> Effect[Result[VerifyKey, CryptoError]]
```

An operation of capability `Crypto`.

#### `Crypto.importCipherKey`

```bynk,ignore
fn importCipherKey(key: Bytes) -> Effect[Result[CipherKey, CryptoError]]
```

An operation of capability `Crypto`.

#### `Crypto.importCipherKeyFromSecret`

```bynk,ignore
fn importCipherKeyFromSecret(secret: Secret) -> Effect[Result[CipherKey, CryptoError]]
```

An operation of capability `Crypto`.

#### `Crypto.seal`

```bynk,ignore
fn seal(key: CipherKey, plaintext: Bytes, scope: Bytes) -> Effect[Bytes]
```

An operation of capability `Crypto`.

#### `Crypto.open`

```bynk,ignore
fn open(key: CipherKey, sealed: Bytes, scope: Bytes) -> Effect[Result[Bytes, CryptoError]]
```

An operation of capability `Crypto`.

#### `Crypto.deriveKey`

```bynk,ignore
fn deriveKey(secret: Bytes, salt: Bytes, info: Bytes, length: Int) -> Effect[Bytes]
```

An operation of capability `Crypto`.

#### `Crypto.hashPassword`

```bynk,ignore
fn hashPassword(password: String) -> Effect[String]
```

An operation of capability `Crypto`.

#### `Crypto.verifyPassword`

```bynk,ignore
fn verifyPassword(password: String, stored: String) -> Effect[Bool]
```

An operation of capability `Crypto`.

#### `Crypto.needsRehash`

```bynk,ignore
fn needsRehash(stored: String) -> Effect[Bool]
```

An operation of capability `Crypto`.

#### `Crypto.sign`

```bynk,ignore
fn sign(key: SigningKey, data: Bytes) -> Effect[Bytes]
```

An operation of capability `Crypto`.

#### `Crypto.verify`

```bynk,ignore
fn verify(key: VerifyKey, data: Bytes, signature: Bytes) -> Effect[Bool]
```

An operation of capability `Crypto`.

### `Crypto = CryptoProvider`

```bynk,ignore
provides Crypto = CryptoProvider
```

## Source

`bynk/crypto.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.crypto}}
