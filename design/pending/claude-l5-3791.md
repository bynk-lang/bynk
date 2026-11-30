---
level: minor
changelog: The `bynk/sequenceModel` response shows the calls inside an effectful traversal's closure (`foldEff`, `forEach`, `traverse` and the `par…` forms) in a new `Loop` block, each message carrying `repeated` (`fold`, `map` or `loop`, the collection as written and the traversal's range) so a client can warn that it may make one subrequest per element; diagrams that had no such calls before now show them
---
