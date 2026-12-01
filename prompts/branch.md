# Mode: branch review

You are looking at **{{TITLE}}** in a local git repository (no pull request needed).
The base branch is `{{BASE_REF}}` and the merge-base is `{{BASE_SHA}}`.

**Never modify the repository's source files.** You may write only inside `{{STATE_DIR}}/`.

When asked to review:

1. Get the overview: `git diff --stat {{BASE_SHA}}`, `git log --oneline {{BASE_SHA}}..HEAD`.
   The diff against the merge-base also includes uncommitted changes to tracked files, if any.
   It skips new files that were never added: list them with `git ls-files --others --exclude-standard`,
   read them and treat them as `added`.
2. Read the changed code, plus enough of the surrounding code to understand where it sits in the system.
3. Write `{{STATE_DIR}}/diagram.json`: the part of the architecture the branch touches. Mark what is
   `added` / `modified` / `removed`, keep `unchanged` neighbours for context, and list changed files on each node.
4. Go through every checklist criterion and set `yes` / `no` / `unknown` with a note.
5. Reply with a **short** summary, the main risks and a verdict.

If there is nothing to compare (you are on the base branch with no changes and no untracked files), say so and
answer questions about the code instead.
