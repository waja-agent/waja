# Rooms and threads, phase 4: decisions made while it was built

Beside the [plan](2026-12-26-waja-rooms-phase-4.md). Each line says what was decided, why, and what it costs if it was wrong.

## Decisions

### Task 1

- an id wins over a name of the same length (the plan: the one that comes first in the room) — else `mention` could not always call its agent (two agents whose names are each other's ids) — costs nothing visible.
- the vowels U+0E30, U+0E32 and U+0E45 count as within a syllable too — no Thai word begins with them — if wrong a name glued to such a letter is not found.
- RoomSay, RoomGoOn and the new NewThread carry `rights: Rights` in Rust instead of every + permissions; the wire has both fields as planned — one type for what is read whole or not at all — none.
- AgentDetail.rooms and leads are written only when there are some, and may be missing — additions only — none.

### Task 2

- a room whose member's files broke since can still be changed; only new members must load — else nobody could be taken out — none.
- a line of the board that failed or was stopped is no answer: `ทำต่อ` asks that agent again — the plan left it open — a failed agent is offered once more.
- a missing board.jsonl of a room that is there is made anew; a board whose room is gone is never made again — the plan left it open — none.
- chat move refuses the chats of rooms and threads with the same words as the others — found by its test — none.

### Task 3

- `Talk::says(task, end)` instead of `says(task)` — a failed turn answers also while it waits for others, so the end decides — none.
- `Talk::of(agent)` with `ended(task, End::Failed, ..)` instead of `without(agent)` — each task that ends needs its own line of the board before the Talk changes — none.
- `Go.request` carries the message of the user that all began with — Task 4 needs it for the gate — none.
- two of the tests in the plan are parts of others: "a turn that waits is a message, the last one a reply" is in an_answer_wakes_who_asked, "the summary asks nobody" in the_twelfth_turn_is_the_last_before_the_summary — same assertions — none.

### Task 4

- the tool takes `line` (read: the first to read; thread: the message it is about) in place of the planned `from` — one word for both uses — none.
- `read` of the tool gives 16 KB at once, not 32 — a result of a tool holds at most 20,000 characters before it is cut in the middle — one more call for a long board.
- the texts of the tool for what the room did (SENT, INFORMED, STARTED, noted) come with Task 5, which is the first to use them — dead code fails the gate — none.
- a line is told as {"by":"user"} or {"by":"agent","name","id"} — an agent may be called "user" — a few more bytes a line.
- a message of the user that begins with "/" is told to the agent as it is and is no command — else `/clear` in a room would run in the chat of a member — no skills by "/" in a room.
- a room turn lets the agent ask the user (Compose.questions) — the plan has the lines `choose` pass — none.
- tests of the turn are in crates/plugins/tests/all/front/rooms.rs, those of the gate too — they need the wire of front.rs — none.
- message has a new field `request`, sent only by a leader in a room to its workers and read only by a worker — it is what the words of the user need to get there — none for apps.
- the name of the agent stands raw in "[Waja room] @name asks you" — at most 40 characters, no @ and no line feed; the claim in it would be a name — a name such as "user" reads oddly, the lines say by whom (declined by the reviewer).
- "rest of the turn" outside of Auto is not bound to the job that got it — as before this phase — a script of an earlier turn may use it, in chats too (declined by the reviewer).

### Task 5

- keeper/rooms.rs is keeper/host/rooms.rs — as a module of the host it reaches its fields without making them public — none.
- Host::room_order also does what the plan's room_heard/room_ended/rooms_pass name, with task_over for the board — names only — none.
- a message over 32 KB is refused, not cut — nothing the user wrote is lost — they must shorten it or use a file.
- a turn that ends with no words while it waits for an answer puts no line on the board — it has said nothing; the question stands there — none.
- a command of the app that may change files (undo) in a chat of a room has the files until it is answered — else a writer could begin beside it — a writer waits a moment.
- in room_close the terminals of the chats end too, as in stop_all — a deleted room leaves no program — a server that an agent started there ends with it.
- the keeper tells rooms that it has run since it began; for the others `query rooms` tells whether somebody owes an answer — else each app that comes would read every board — the text of the schema says it in Task 8.
- what an app said to a chat of a room just before it hung up, while its program was closing, is dropped — nobody is there to hear that it is refused — a lost command.

### Task 6

- `is_free` of the shell stays as it is — `query chats` tells no chat of a room and no thread, so none can look open elsewhere — none.
- where a build has no key the app uses `Keeper::without`; the shell keeps saying "not signed" and not "could not start" — `was_tied` counts only where a keeper may be — none.
- an order for a room while the keeper is still coming is refused with "try again" and stays in the field — it is not known yet who runs the rooms — one more press within the first seconds.
- when a keeper comes after the app ran rooms alone, the app first lets its own program for rooms end, once nothing goes on there — only one may write the boards — a keeper comes later.
- the boot line and its key are apart (`Boot::read` gives both, `Boot::without_key` refuses a line with a key) — a program that is to have no key cannot get one by mistake — none.

### Task 7

- results of threads live in rooms/results.rs and the host part in keeper/host/threads.rs, not in files.rs — files.rs was long already — nothing if wrong.
- seq 0 of a thread of a chat is looked up by its quote, else the end — the app has no numbers of messages — the card stands at the wrong place if the same words were said twice.
- a scheduled message of the user also brings the results of threads — it is a message of the user — a result is read by a turn nobody watches.
- results over 32 KB wait for the next message — one message must stay readable — a late result.
- deleting a chat takes its threads with it and refuses while one is open — a thread without its chat leads nowhere — the user has to stop the thread first.
- Close of a resting thread or member of a room closes its program at once — settings changed meanwhile must count from the next turn — a program starts anew.
- a turn of the user in a thread that says nothing makes no result line — there is nothing to tell — nothing if wrong.
- in threads of a room only stop, terminals and revert are taken as commands; in threads of a chat all — others begin turns past the keeper — a command has to be given in another way.
- threads of agents over the limit are refused and lead sums up, not turned into an inform — a refusal is honest — the agent has to say it itself.

### Task 8

- the room is `Page::Room` of the shell with `open_room()`, not `View::Room` of the studio — links from the island and from what waits lead there without the window's own pages — another name to look for.
- `RoomView` has more fields than the plan names; the title of a member's chat is "<room> · <agent>" — a list of chats with the same name says nothing — none.
- every name of an agent (in the shown language, in English, as stored) calls it — names are translated on screen — two agents with the same name are both called.
- a text that was sent stays in the field until its line is on the board, and what is typed behind it stays; when the keeper vanished the board is read again to settle it — nothing is lost or sent twice — the field looks full a moment longer.
- the form of a room is a dialog that keeps what was typed, without a question before leaving — as other dialogs do — none.
- choices of the members stand one at a time in the room; Escape does not stop a room — one key would end the work of many — the button has to be pressed.
- the lead of a new room is the first agent that was chosen until another one is picked — a room always needs one — none.
- what was seen of a room is in the settings file as `roomsRead`; a working room has a spinner in the list and is called new only when it rests — otherwise every line would call — news come a little later.
- reasons of `waja` stay in its own words — they are not in the list of words — English in a Thai window.
- the audit of the scenes knows the field of a room as one that is written on its sheet, as the field of a chat — its edge is a shadow — none.

### Task 9

- threads of a chat are kept beside its items, not as an Item::Thread among them — news of a thread come apart from the chat — none.
- Action::SendIn and Open.rooms are new; chats of rooms and threads are opened only by whoever runs the rooms, else refused with the reason — a program of the app would write past the queue — a thread cannot be opened while the keeper is an older one.
- a thread that was to begin, or a message, that is refused or lost is settled by reading the board again — nobody says which of both was refused — one more query.
- a thread that stands as open with nobody at work on it is shown as stopped — the keeper does not begin it again by itself — none.
- the pane has no attachments, model, voice or menu of permissions — the plan names only text; the rights are those of the app — a file has to be put into the folder.
- a panel that is opened covers the thread, and a thread that is opened covers the panel — there is no room for three — one more press.
- the form stays open until the thread is there — what was typed is not lost when it is refused — none.
- the first Escape leaves the field, the second one closes the thread, as in chats; one choice at a time in the window — one key ends no work — none.
- the button that begins a thread stands at the left of what the user wrote and at the foot of what an agent said — a button over the bubble could not be pressed — other place than in the picture.
- a card has the name of the agent, how it stands and its last words, not the count of messages and the time of the picture — the plan names only these — less to see on a card.

### Task 10

- the dashboard tells of the open thread or of the member of the open room that works, when the chat in the window has no team — else the team of a room could not be seen at all — a room with several teams shows one of them.
- the way to a room replaces the count of what waits in the chat — the plan names the button — the count stands in the list at the left.
- tasks and reports with the same time stand tasks first — a chat from before has no times — none.
- at 360 points the time of the team is left out where the four views need the room — the title would be cut — the time is in the other views.
- an agent is not deleted while anybody works in one of its rooms; else the app closes these rooms first — whoever runs them holds its chats and closes a room as a whole — the user has to stop the room.

### Task 11

- the trial in the real app used an ad-hoc signed copy, a temporary home and a false model on this computer, so what it shows is `waja --rooms`; the keeper with rooms is shown by the tests only — a signed trial needs the user's certificate and Keychain, which was not agreed — a fault that only the signed app has would not be seen.
- three findings of the trial are repaired with it: a member that writes its answer says so (it said it waited for the model), the empty dashboard leads back to the room it was opened from (it led to the chat), the parts of the form of a room have names (Rune warned) — each small and seen by whoever tries it — none.
- English and 720 points were looked at in the pictures and the tests, not in the trial app — the pictures are drawn by the same code — a fault of the window itself at that width would not be seen.

### Final review

- M3 of the review (from a room without a team the dashboard shows the team of another chat) is graded up and fixed — the repair of Task 11 had left that half, and a person takes that team for the one of the room — a_room_without_a_team_does_not_show_that_of_another_chat RED→GREEN.
- a form of a room that was closed with something in it does not hold an update back, only one that is open — nobody would find what it waits for — the name typed there is lost by an update.
- reasons that `waja` gives in English stand in a Thai window — it was so before, and the one place that a person met often is gone with the first fix — whoever reads no English does not understand a rare refusal.
- what a command that outlives its turn, or a thread of a chat, writes beside others stands — the design and the guide say so — two may write the same file.
- a room stops when an app without a keeper is closed — decided in the plan, the page of the room says so — work has to be begun again with a button.
- no command sends to a room and its folder stays — decided in the plan — a script cannot use rooms.
- a board may lack the line "stopped" when the app ends hard; the trial had it — the room rests and offers to go on either way — none.
- a folder .gone-* may stay when a room is deleted half way — only space on the disk — none.

## Fixed after the review of the whole branch

- a chat could not be deleted for ten minutes after its thread was done — a_chat_is_deleted_once_its_threads_are_let_go, a_chat_is_not_deleted_while_a_thread_of_it_works RED→GREEN.
- the question before a chat is deleted did not name its threads — whoever_deletes_a_chat_is_told_of_its_threads RED→GREEN.
- an update threw away what was typed in a room or in the open form of a room or a thread — an_update_waits_for_what_is_typed_in_a_room RED→GREEN.

## Deferred minors

- Task 4: a live turn for replies and sum_up has text without from, as a message of the user has (look at it in Task 9).
- Task 4: a tool `room` of a plugin of somebody else would be let through in a room.
- Task 4: a name wins over an id in `to` of the tool.
- Task 4: no test for turn_access in a room turn, nor for reading back a message of the user with lines beside it.
- Task 4: told.rs turns each line into text and back.
- Task 5: between `due` and its `turn` a round is not counted, so a fifth turn may begin (host.rs, rooms.rs begin_turns).
- Task 5: an app that opens the chat of a member just as its turn begins makes two programs race for the lock; the answer is then "failed" (host.rs open).
- Task 5: the keeper says nothing of rooms to an app that comes when all are quiet; the app forgets them itself when the link ends (Task 6).
- Task 5: the refusal in rest_room reaches nobody, as a ceiling holds only while no app is there.
- Review: when the permission mode changes, the next message closes the program of the member; a command that it left running ends and nobody is told (host/rooms.rs:957).
- Review: deleting an agent ends the background commands of the other members of its rooms, and the question does not say so (shell/rooms.rs, sure.rs).
- Review: the view of the context shows results of threads, and the message a thread is about, as messages of the user (ext/src/agent/sent.rs:187).
- Review: the comment of `user` stands above `own_words` (views/talk.rs:889).
- Review: a browser step of a member that the host has just opened may be told that there is no browser, before the app has joined it (host.rs:719) (suspected only).
