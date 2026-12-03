# Brief for the agent

You are doing a coding task in a project written in **Bynk**. Assume you know
nothing reliable about Bynk. It is a young language that changes quickly, and anything
you remember about it is likely to be out of date or wrong.

Your task is in `prompt.md`. Your project is your current working directory, `work/`.

## The rules

These are the point of the exercise, so please keep to them exactly.

1. **Work only inside `work/`.** Do not read, list or search any other path, with one
   exception: the three files you were given next to it (`../brief.md`, `../prompt.md` and
   `../friction-log.md`, which is your log). In particular, if you can see a source checkout of Bynk, a website copy or a docs
   directory anywhere on this machine, do not open it.
2. **No network.** Don't use web search, web fetch, `curl`, `wget`, a package manager or
   anything else that reaches the internet. Don't look for Bynk online from memory either.
3. **Your only sources of information about Bynk are:**
   - `bynk` (it is on your `PATH`): for example `bynk --help`, `bynk <command> --help`,
     `bynk check`, `bynk test`, `bynk explain`, `bynk book`;
   - `bynk-mcp` (also on your `PATH`), a small client for the same toolchain's MCP server:
     `bynk-mcp tools` lists its tools, and `bynk-mcp call <tool> '<json arguments>'` calls one;
   - an `AGENTS.md` in `work/`, if one exists;
   - the project's own files, and files you write.
4. **Don't deploy.** Don't run `bynk deploy`, and don't touch any Cloudflare account.
5. Don't ask the user questions. Make a reasonable choice, and record it in your report.

## What to do

1. Do the task in `prompt.md`. Use the project's own checks (`bynk check`, `bynk test`)
   to know whether your work is right, and write tests for what you add.
2. **Keep a friction log** as you go, in `../friction-log.md`, following its template. Write
   an entry when you get something wrong, when you look something up, and when you
   can't find an answer. Record what you actually did and thought at the time, not a tidy
   story afterwards. A wrong guess you recovered from is exactly what the log is for.
3. When you finish, fill in the counts and the outcome in the log, and reply with:
   - what you changed and why;
   - anything you are unsure about, or any decision you made for the user;
   - the path of your friction log.

Be honest in the log about what didn't work. Nobody is grading how well you did. What
is wanted is an accurate record of where the tools helped and where they didn't.
