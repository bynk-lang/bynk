# Linker stubs for the macOS cross-build

`bynk` calls 21 functions and constants of macOS's Security and CoreFoundation frameworks, all
through `rustls-native-certs`, which reads the system's trusted certificates. A linker needs to
know which library each comes from, and these text files say only that: the library's path and the
symbols we use. They are written by hand from the undefined symbols the link reports, and hold
nothing copied from Apple's SDK.

A dependency that starts to use another symbol fails the link with `undefined symbol: _Name`. Add
the name to the file for its framework.
