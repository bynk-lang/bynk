---
level: patch
changelog: The `due.yml` comparison of cron-started and due-started periodic runs (S3.2, #4902) now records, per workflow since the lazy trigger went live, how late each due start was and three flags (a due start inside the previous run's window, a cron run duplicating a due start, a gap of more than two windows), and `due-check.py --compare --markdown` prints it for the two-week review
---
