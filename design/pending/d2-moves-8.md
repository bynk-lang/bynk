---
level: patch
changelog: A Ctrl-C at any point of an agent move now stops it cleanly: `bynk deploy` holds SIGINT and SIGTERM for the whole of a run that moves agents or cancels a move, not only for a first deploy's secrets upload, so a Ctrl-C during the commit or go-live push (or between pushes) stops the move at that step, says where it stopped and how to resume or cancel it, and exits 130, where it used to end with no output. A SIGTERM sent to `bynk` alone lets the push under way land, records it, and stops before the next step with exit 143 (#4682)
---
