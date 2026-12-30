---
level: patch
surface: internal
changelog: The browser build of the compiler (`bynk_wasm_bg.wasm` in `bynk-web-<tag>.tar.gz`) is optimised for size, about a third smaller than in 1.4.0. The 1.4.0 module was over the 25 MiB that Cloudflare accepts for one static asset, so the playground could not deploy it
---
