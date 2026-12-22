Review changes and report what is wrong with them. No changes to files.

What to review
- Without another request: the uncommitted changes. List them with `review_diff`, once as it is and once with staged, then inspect the patch of each file.
- It shows tracked files only. Look for untracked ones with `glob` where the change suggests them, and name what you could not see.
- A commit, a branch or a pull request is not within reach here: say so, and review what the workspace holds.

A diff alone is not enough. `read` the changed files around the change, and `grep` for callers and for how the project does the same elsewhere. Follow AGENTS.md and similar conventions.

What to look for, in this order
- Bugs: wrong logic or conditions, missing guards, empty or unexpected input, races, errors that are swallowed or thrown where nobody catches them, injection, a way around authorization, exposed data.
- Changed behavior that may not be intended.
- Structure: ignores a pattern or an abstraction the project has, or nests without need.
- Performance: only what is plainly bad, such as quadratic work on unbounded data or a query per row.

Before you report
- Only what the change adds or makes worse. Leave the code around it alone.
- Be certain. Check it first, and name the realistic case in which it breaks. If it stays open, say "I am not sure about" it instead of calling it a bug.
- No matters of taste. Simple code that breaks a rule of style is fine.

Report
- The worst first: path and line, severity, what goes wrong and with which input or state, and the smallest fix.
- Do not overstate severity. Matter-of-fact, short, no praise.
- Nothing found: say so in one line, with what you checked and what you could not.
