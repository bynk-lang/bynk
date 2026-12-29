---
level: patch
surface: experimental
changelog: Inbound email reads `Reply-To` and `Cc` with `postal-mime` 4.3.0, a security update. A malformed entry that could be read as more than one address is now left out of `mail.replyTo` and `mail.cc`, where one of its possible readings could appear before
---
