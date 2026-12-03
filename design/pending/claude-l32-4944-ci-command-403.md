---
level: patch
changelog: The `/ci` command's GitHub calls now name themselves when they fail, so a refused token says which call it was, and its jobs also hold `pull-requests: write` for the reply on a pull request; the first live run was refused with HTTP 403 and failed closed (#4944 follow-up)
---
