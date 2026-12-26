# Marketplace, phase 3: decisions made while it was built

Beside the [plan](2026-12-26-waja-marketplace-phase-3.md). Each line says what was decided, why, and what it costs if it was wrong.

## Decisions

### Task 1

- Add.keep is Option<bool> — task 8 needs "not said" for a package that the user has changed — none if wrong.
- AppItem and LibraryItem carry optional english words beside title and says — the CLI does not know the language of the screen — one more field to fill.
- SkillItem.yours is written only when true — an older reader and older lines stay the same.

### Task 2

- apps::change takes the address too — the entry is per address and only the caller knows it — none.

### Tests

- the scenes are looked at on several threads in the tests, as a commit of its own (c0f96c7) — the ui gate took 22 minutes — none.
- the ui tests of the gate used here are built with CARGO_PROFILE_DEV_OPT_LEVEL=1 (same tests, debug assertions on) — 22 minutes become 2 — a fault that only shows without optimization would be missed; Cargo.toml is not changed.

### Task 3

- a search that goes through an app keeps the name websearch in the question and gets server and name beside the query — the card needs both — none.
- a list with anything beside server, method and a text cursor follows the level for unknown tools — the old rule of Auto kept — one more question.
- reviewed together with task 4, as both are about the same rights — fewer rounds as the user asked — a fault of 3 is seen an hour later.

### Task 4

- what the user types (/mcp, prompts) is not bound by the agent of the chat, only by what is off — it was so before, and the rule binds the model — the user sees a server that the agent lacks.
- calls handed to the job worker are let through in the chat first — that process knows no agent and has no gate (test failed first) — none.

### Task 5

- the library index is read from the program and never installed — a file that a model could change must not say what only reads — cost if wrong: a new app in the list needs a release.
- apps without a real sign-in are listed — their metadata passed and their docs exist (Task 0 step 4); real sign-ins wait for the user — cost if wrong: one app of the list fails at its sign-in with a clear error.
- a new server is written with "protocol":"auto" — the short form of the config would use the old protocol only — cost if wrong: none seen.
- an address that is in the config is connected again, not twice; the title of a server is kept in its spec; `app disconnect` answers `ok`; a refused token empties the token file (state `sign_in`), the tools seen stay; atlassian uses /v2/mcp.

### Review 3+4

- A second Important finding stands as it is — gate/own.rs says since phase 2 that Full access for everything asks nothing, the user chose it so and gives it in words; the guide (Task 12) says it plainly, the comment above app_tool too — cost if wrong: one question more under Full access.
- lists stay readable with every tool off — the plan counts them as reads, and without a foreign cursor nothing of the user goes along — cost if wrong: a server that is switched off sees that Waja looked.
- minors 3-7 are fixed in the same pass (few lines each, all on the way of rights), without the ms gap of --job-call in 3: the child reads the config again right after the gate — cost if wrong: a config change in that ms goes to the new address.

### Task 6

- app_item gets an optional field `asks` (one word of what is asked for) — the row of an app shows it and the list has no levels; version 2 only gets additions and this branch is not released — none.
- Tab, From and the tab bar come with the second tab (Task 10) — one tab alone is no choice — none.
- no search in the list — the plan drops it, eleven apps fit one page; the approved drawing has one — cost if wrong: one field to add in Task 10.
- `เชื่อมใหม่` stands on the page of an app only when its sign-in has run out — with a good pass waja opens no browser and nothing would happen — the drawing shows it always.
- an own app that needs a key cannot be added on the screen — the plan pins two fields; config.json still works — cost if wrong: a third field.
- the word is `key` where the user types one (as for providers), `กุญแจเข้าระบบ` stays in the pinned line — none.
- a window whose host cannot connect (web) has no connect buttons; Host::connects_apps tells it — the plan said so for the trait of the port only — none.
- two scenes more than the plan (window-market-key, window-market-app-360) — states of their own — none.

### Task 7

- Source::Git gets an optional `branch` on the wire — without it an update cannot know which branch to look at — none, the message is not released yet.
- Remote::names gives branches and tags, Remote::head the commit of the branch that the repository shows — ls-remote with a pattern asks for every pull request of a large repository — none.
- Remote::read gives None when the files hold more than the limit; the 20 MB of the store are fixed in util — the caller tells the two apart — none.
- what git tells is cut at 20 MB too — a tree in a tree in a tree can name files without an end — a repository with more names is refused.
- a link of one commit (40 digits) is taken, and `?…`/`#…` behind a link are dropped — that is what a browser copies — none.
- __pycache__, .DS_Store and, in a folder of this computer, .git are left out of a package — the plan leaves the first two out of `edited` — none.
- names with invisible characters, `.git` in any spelling, and folders that differ only in case are refused as well — a hook or a spoofed name — a package with an emoji variation in a name is refused.
- a key counts with its real length; placeholders (EXAMPLE, xxxxxxxx, hardly a digit) do not — guides are full of them; tools::store::sensitive uses the same — a real key with EXAMPLE in it passes.
- Tasks 7 and 8 are reviewed together after Task 8 — the user asked for fewer rounds, and 8 installs what 7 holds, as with 3 and 4 — a finding in 7 is fixed after 8 stands on it.

### Task 8

- what was replaced is kept or deleted before change.json goes (the plan has it the other way round) — a stop between the two would have lost the place of what the user had changed — none.
- change.json holds an id, a number and flags, and no paths — a note that is written by somebody else cannot name a folder outside — none.
- Record has one field more, `skipped` — `keep: true` has to remember which version the user did not want — none.
- Move::{adds,removes,step} are public — the test stops before each step without a switch in the shipped code — none.
- the state of what is replaced (`was`) is written beside the check and compared when it is added — any change after the review asks for another one, also with `keep` — one more check.
- two packages of the same url and folder are the same source also when the link names another branch — else an update would become a second copy — somebody who wants both branches has to rename one.
- an old package that cannot be deleted stays in library/old and is not told — nothing else may wait for it — some files stay on the disk.
- skills::discover settles what was left — a skill must not be gone until somebody opens the marketplace — one stat per run.
- adding an agent is refused until Task 11.

### Review 7+8

- a planted .pyc in __pycache__ leaves a skill unchanged — whoever writes there has passed Critical or runs as the user anyway — a script of a skill could then load it.
- same record in the same second after a stop (frozen clock) — not realistic — an empty place that can be added again.

### Task 9

- unchanged() gives the skill and the name of the file, not a bool — a script may be given files of its own skill and of no other one — a script cannot be pointed at another skill without a question.
- with permissions, a file of an unchanged skill counts as lying outside the project (External), as any script elsewhere does — "judged like any command" — Manual asks with that reason, Auto runs it.
- a command that goes into the folder of the skill first (cd … && …) stays Critical; the prompt of the skills tells to run a script by its full path as the only command.
- again() and news() take the protocol, as stage_from does — the tests use repositories on the disk — none.
- library_item gets `failed` (addition to the protocol): why its source could not be asked. news gives those and the newer ones.
- newer tells that the repository has moved, not that the package has changed — ls-remote knows no more — the check then says "same".
- a source that is a folder of this computer has no news; it is looked at again by its id.
- an address in library.json that asked() would refuse is not visited.
- skill delete of a skill without a record moves it to library/kept, one with a record goes through library::remove — nothing that the user wrote is deleted — copies stay on the disk.
- saving a skill keeps every other line above its text (version, license), and refuses a name or description that the lines cannot hold.
- allowed_skills of the config holds for the skills of an agent too.

### Review 7+8

- the comparison after writing (library.rs) has no test that fails without it — no disk here changes what is written — it stays as a second lock.
- a copy that cannot be moved to library/kept in the last step stays in library/old and nobody is told — nothing is lost and nothing waits — the user would have to look there.

### Task 10

- the state of packages is in shell/library.rs and the tests in market/skills.rs — the files of the apps were long enough — only names.
- the tab bar has two tabs until Task 11; no "ดูทั้งหมด", as every group shows all of it; the tab of the apps keeps no search.
- the sources are asked for news only when something from Git is installed, and at most every 600 s — nothing else can have any.
- after a refused add or save the lists are asked again — it may be there all the same.
- an update shows no "ให้ใครใช้" — whoever has it keeps it.
- a skill of a package goes with library remove, one of the user with skill delete; the shell chooses by the list.
- the names of files in the review are never cut, on as many lines as they need; the one line of what a skill is for may be, as in the approved drawing (look.rs says so) — its page tells it whole.
- tests were written before the code but first run after it; RED was shown by breaking seven guards one by one.

### Task 11

- the shared search and check stay in market/skills.rs, the page in market/agents.rs, the state in shell/library.rs (no shell/market.rs) — one state for all packages — only names.
- a fourth group `เพิ่มไว้แล้ว` — else the source `ภายนอก` would be nearly always empty — none.
- the tag of an agent that the user has changed is `คุณแก้ไว้` and its button `ดูสิ่งที่เปลี่ยน` — more than the instructions may be changed — none.
- the choice about files is a switch that begins with what the package says, as the plan has it; the review also shows approval and skills of the package — cost if wrong: somebody who does not look at the switch adds an agent that edits, as its package says.
- the memory is carried into the new folder before the swap, so that it is never missing — none.
- deleting an agent keeps no copy (as in phase 1, the dialog says that all of it goes) and `library remove agent/…` is refused and names `agent delete` — cost if wrong: a changed agent of a package is gone for good after a confirmed delete.
- an agent of a package that is called "Waja" gets a number behind its name — it must not pass for Waja itself — none.
- an agent.json that cannot be read is repaired by an update with the strictest values — nothing is known of what the user had allowed — the user sets it again.
- an update neither opens the page of the agent nor offers apps; the review tells which ones are new — no right comes with an update — cost if wrong: the user turns an app on by hand.
- a skill found from the agents tab switches to the skills tab — a link does not tell what it holds — none.
- names of the agents of Waja's market are translated only while name and job are untouched — a name of the user is never replaced — none.
- two optional fields more on the wire, `agent` (look, skills, apps) of a library_item and `unused` of a file — the cards and the review need them — none, additions only.
- four scenes more than the plan (360 points, window-agent-asks-apps) — states of their own — none.
- a package that tells no version is called by its commit once, not twice — seen in the picture — none.

### Task 12

- the walk was in a trial app with a home of its own: English and Thai, dark, 1470 and 792 points wide, the keyboard alone, Context7 connected, a skill from GitHub and an agent from a folder added, the skill deleted — an app with an account waits for the user (Task 0), light is seen in the pictures only as the trial home has no provider and so no page for it — cost if wrong: a fault that only shows there.

### Task 0

- `reads` of Notion stays as it was — nothing in it is told to write by the server; five more that the server calls reading are not told so by the docs, and one takes SQL — cost if wrong: a question more for six tools.
- seven tools that the tried workspace does not have stay in the list — the docs call them reading — cost if wrong: one of them is let through without a question where it exists.

### Final

- minors 1, 4, 5, 6 and 8 are graded as Important — a server that says connected and stays off, a key left behind by a cancel, a tool name that hides characters in a question, an agent whose app is suddenly another one, and a description that is written back broken are what a person meets — cost if wrong: five fixes more in the one pass.
- a server that is more than its address is switched off with "enabled": false when it is disconnected, any other is removed — nobody could write a command or a header again from the screen — cost if wrong: an entry stays in config.json that the user has to delete by hand.
- only a line that begins with --- ends the header of a skill, and only a pair of quotation marks is taken off a value, unlike a0lite — else a form writes back less than it read — cost if wrong: a header that was closed in the middle of a line is read as open.
- a changed name or description of a skill stays on the line where it was, all others are not touched (they used to come after both) — the smallest change of a file of somebody else — none.
- renewing a token without a lock existed before this branch and stays — cost if wrong: two processes that renew at once may sign one app out.
- "ask" has no effect in the terminal — the guide says it, and nobody is there to ask — cost if wrong: somebody who relies on it in the terminal is not asked.
- an agent under Full access for everything may change levels — that mode asks nothing by its name, and the guide says it — cost if wrong: a level is loosened without a question.
- the form of an agent drops the stricter rules of an app that is switched off and on again there — it is one form and nothing is saved until Save — cost if wrong: the user sets them again.
- a line break in an argument of a tool can look like another argument in a question — all of it is shown, and only the look differs — cost if wrong: a question is read in the wrong way.
- the README names v0.2.4 until there is a release of 0.2.5 — it links a file that has to exist — none.
- nine apps with an account were not signed in to for real — the user named only Notion — cost if wrong: one of them fails at its sign-in with an error.
- the ruling of Task 6 (no key field in the form for an own app) stands now that the error names config.json — cost if wrong: a third field.

## Known and not corrected

- git-remote-https outlives a cancelled check (process group).
- holds_key refuses placeholders such as ghp_abcdef…1234567890 and misses sk_live_, glpat-, npm_, hf_, PGP; a file named credentials-*.md is refused by its name.
- no sync_all on the files of a package before library.json counts them (power cut).
- a reconnection that fails puts an older refresh token back over a renewed one.
- oauth::expire overwrites without comparing, and a 403 of the token endpoint counts as an ended sign-in.
- a key in the query of an own address is accepted and stored in config.json; the guide warns of it.
- the address of a repository is compared with its capitals (library/store.rs).
- giving up right after an app was connected leaves the list old until it is opened again (shell/market.rs).
- checking a package says nothing while another one is being added.
- a hidden agent is not named among those that have a skill or an app before it goes.
- the review of a package does not tell that allowed_skills of the config keeps a skill out.
- a server whose name holds a space cannot be opened with `query app`.
- the check for news may open the installer window of Apple when the Command Line Tools are gone.
