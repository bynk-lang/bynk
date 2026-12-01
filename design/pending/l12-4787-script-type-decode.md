---
level: patch
changelog: A `<script>` whose `type` is written with a character reference (`text/&#106;avascript`) is read as a browser reads it, so under `csp: computed` its text is hashed when the type is JavaScript and is not when it is data, and `bynk check --unsafe-html` lists speculation rules whose `type` is written that way
---
