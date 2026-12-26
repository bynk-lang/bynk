# Linker stubs for the Apple builds

CI builds the macOS binaries on Linux, without Apple's SDK (`scripts/ci/apple-build.sh`). `bynk`
uses 21 functions and constants of macOS's Security and CoreFoundation frameworks, all through
`rustls-native-certs`, which reads the certificates the Mac trusts. The linker only needs to know
which library each one is in, and that is all these text files say. They were written from the
undefined symbols the link reported, and nothing in them was copied from Apple's SDK.

If a dependency starts to use another symbol, the link fails with `undefined symbol: _Name`. Add
the name to the file for its framework. A name that macOS does not have would link here and fail
when the binary starts, which is one of the things `scripts/ci/apple-check.sh` runs on a Mac to see.
