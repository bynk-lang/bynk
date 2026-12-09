---
level: patch
changelog: bynk test --smoke builds a route's headers argument from the type the route declares (a record such as UploadHeaders is fabricated by Val, only the raw RequestHeaders view is built empty), gives a streamed upload's Stream[Bytes] body one chunk, and skips and names a route whose header record Val cannot fabricate, instead of failing the whole run with "this is a bug in --smoke"
---
