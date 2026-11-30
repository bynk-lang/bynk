# 1153 — A kept Worker is detached from a queue it stops consuming before its push

- **Status:** Accepted (v0.851.3)

**Context.** #4683, found by #4098's live check (A3). Deleting a `from queue` service from a Worker the project keeps failed every deploy: Cloudflare refuses a version without a queue handler while the queue still lists the Worker as its consumer (`11001`), and Bynk only detached consumers in `--prune`'s step, after the push. #4097 and #4601 handle a Worker that is itself orphaned; here the Worker stays and only its consumer goes. The ledger recorded queues per environment, not which Worker consumed which.

**Decision.**

- **The ledger records what each Worker consumes.** `WorkerRecord.consumes` holds the queues (by logical name) the Worker consumed as of the push that recorded it, written once the push succeeds. `None` is no record: a Worker pushed before the field.
- **The plan says so.** For a Worker pushed before, each recorded queue its source no longer consumes is a `consumer detach <queue> from <worker>` line (account names, environment-qualified), before its `redeploy` line, with or without `--prune`, and in the JSON plan as `consumer_detaches`. From the ledger alone: the plan makes no account call for it.
- **The push detaches first, and only the Worker itself.** Before the Worker is pushed again, each such queue is found by name, its consumers listed, and the one consumer whose `script_name` is exactly the Worker's script as last pushed in the environment (a group's `name`, with `-<environment>`) is deleted (`DELETE /queues/{id}/consumers/{consumer_id}`). Another Worker, a name that only starts with it, and an HTTP pull consumer are left alone. A failed detach stops the Worker's push with the queue, the Worker and the reason, and says to run the deploy again or detach it by hand.
- **A Worker recorded before the field asks the account once.** With no `consumes`, the push checks every queue the environment records (made or reused) that the Worker no longer consumes, detaches it where it is listed, and says so in a note; the push then writes the record, so this happens once.
- **Resumable.** A queue or consumer already gone (no queue, not listed, a 404) is the end state, and `consumes` changes only with a successful push, so a run that stops after the detach detaches nothing the next time and pushes.
- **An agent move's Workers too.** A Worker in a move set is prepared, not pushed, by the apply (`prepare_push`), and its phase pushes meet the same refusal, so the detach runs there as well, before the move reads or pushes anything. A move's push records what the Worker consumes through the same after-push step.

**Consequences.** Removing a queue consumer from a kept Worker is an ordinary edit again: the deploy detaches and redeploys in one run, and `--prune` then deletes the orphaned queue as before (#4601's vetting is unchanged and finds the Worker already gone). The every-kind apply fixtures gain the fallback's `queues consumer detach` calls before each redeploy and a `consumes` key on each pushed Worker.
