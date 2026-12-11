---
title: Standard library
description: The Bynk source and API of every first-party unit the toolchain ships.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

The first-party units ship with the toolchain, and each page below shows a unit's declarations with their doc comments, and its Bynk source. The source is the toolchain's own: it is what a `uses bynk.url` reads. [The first-party capabilities](/reference/bynk-capabilities/) are the other half of the surface, and say how to use them.

| Unit | Kind | |
|---|---|---|
| [`bynk`](/reference/stdlib/bynk/) | adapter |  |
| [`bynk.cloudflare`](/reference/stdlib/bynk-cloudflare/) | adapter |  |
| [`bynk.list`](/reference/stdlib/bynk-list/) | commons |  |
| [`bynk.map`](/reference/stdlib/bynk-map/) | commons |  |
| [`bynk.string`](/reference/stdlib/bynk-string/) | commons |  |
| [`bynk.locale`](/reference/stdlib/bynk-locale/) | commons |  |
| [`bynk.locale.types`](/reference/stdlib/bynk-locale-types/) | commons |  |
| [`bynk.crypto`](/reference/stdlib/bynk-crypto/) | adapter |  |
| [`bynk.url`](/reference/stdlib/bynk-url/) | commons |  |
| [`bynk.set`](/reference/stdlib/bynk-set/) | commons |  |
| [`bynk.ordering`](/reference/stdlib/bynk-ordering/) | commons |  |
| [`bynk.validation`](/reference/stdlib/bynk-validation/) | commons |  |
| [`bynk.html`](/reference/stdlib/bynk-html/) | commons |  |
| [`bynk.decode`](/reference/stdlib/bynk-decode/) | commons |  |
| [`bynk.range`](/reference/stdlib/bynk-range/) | commons |  |
| [`bynk.testing`](/reference/stdlib/bynk-testing/) | adapter | The toolchain's own test support: an in-memory store whose reads are typed, so the compiler's call-site decode of a first-party capability reply (#3458) is exercised end to end. |
